//! 2REF12EII_P_2 — LG GF-L570PL (AU) / GML844PZKZ (EU) French door refrigerator.
//!
//! Shares `dev_2ref11eii__m2`'s 9-byte status layout, 10EB/10EC/10A8 frames, and
//! F017 settings, with native 1..7 (6..0 °C) / 1..9 (-16..-24 °C) Celsius tables,
//! a settable Pure N Fresh `Off` mode, Express Freeze / Pure N Fresh names, and
//! all-0xFF untouched F017 bytes. Port of upstream PR #394.

use super::dev_2ref11eii__m2::Device;
use crate::device_trait::DeviceHandler;
use rethink_core::{HaConnection, Metadata, Thinq2Device};
use std::sync::Arc;

pub fn create(
    ha: Arc<dyn HaConnection>,
    thinq: Arc<dyn Thinq2Device>,
    meta: Metadata,
) -> Arc<dyn DeviceHandler> {
    Device::new(ha, thinq, meta)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rethink_core::{hex_decode, hex_encode, MockHaConnection, MockThinq2Device, PropertyValue};
    use serde_json::json;

    const DEVICE_ID: &str = "test-id";
    const MODEL_ID: &str = "2REF12EII_P_2";

    // Captured from a live 2REF12EII_P_2 (GF-L570PL, AU, Celsius).
    const CLOUD_CMD_START_QUERY: &str = "AA0EF0ED1211010000010400EBBB";
    const SAMPLE_INITIAL: &str = "AA0F10EB0204030101020600019DBB";

    const CMD_EXPRESS_ON: &str = "AA2FF017FFFFFF02FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFEFBB";
    const DELTA_EXPRESS_ON: &str = "AA1810EC020403010102060001020403020102060001B2BB";
    const CMD_EXPRESS_OFF: &str = "AA2FF017FFFFFF01FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFECBB";
    const DELTA_EXPRESS_OFF: &str = "AA1810EC020403020102060001020403010102060001B2BB";

    const CMD_FRIDGE_2C: &str = "AA2FF017FF05FFFFFFFFFFFF01FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFEABB";
    const DELTA_FRIDGE_2C: &str = "AA1810EC020403010102060001020503010102060001B2BB";
    const CMD_FRIDGE_3C: &str = "AA2FF017FF04FFFFFFFFFFFF01FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFEBBB";

    const CMD_FREEZER_M19C: &str = "AA2FF017FFFF04FFFFFFFFFF01FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFEBBB";
    const DELTA_FREEZER_M19C: &str = "AA1810EC020403010102060001020404010102060001B2BB";
    const CMD_FREEZER_M18C: &str = "AA2FF017FFFF03FFFFFFFFFF01FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFE8BB";

    const CMD_FRESH_AIR_AUTO: &str = "AA2FF017FFFFFFFF02FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFEFBB";
    const DELTA_FRESH_AIR_AUTO: &str = "AA1810EC020403010102060001020403010202060001B2BB";
    const DELTA_FRESH_AIR_POWER: &str = "AA1810EC020403010202060001020403010302060001BCBB";
    const CMD_FRESH_AIR_OFF: &str = "AA2FF017FFFFFFFF01FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFECBB";
    const DELTA_FRESH_AIR_OFF: &str = "AA1810EC020403010302060001020403010102060001BDBB";

    const CMD_SMART_GRID_OFF: &str = "AA2FF017FFFFFFFFFF00FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFEDBB";
    const DELTA_SMART_GRID_OFF: &str = "AA1810EC020403010102060001020403010100060001B1BB";
    const DELTA_SMART_GRID_SEASONAL: &str = "AA1810EC020403010100060001020403010102060001B1BB";

    const FRIDGE_DOOR_OPEN: &str = "AA0810A8010139BB";
    const FRIDGE_DOOR_CLOSED: &str = "AA0810A801003EBB";
    const FREEZER_DOOR_OPEN: &str = "AA0810A8020138BB";
    const FREEZER_DOOR_CLOSED: &str = "AA0810A8020039BB";
    const DELTA_DOOR_OPEN: &str = "AA1810EC020403010102060001020403010102060101B2BB";
    const DELTA_DOORS_CLOSED: &str = "AA1810EC020403010102060101020403010102060001B2BB";

    fn make() -> (Arc<MockHaConnection>, Arc<MockThinq2Device>, Arc<dyn DeviceHandler>) {
        let ha = MockHaConnection::new();
        let meta = Metadata::new(MODEL_ID, MODEL_ID, "clip_hna_v1.9.230");
        let thinq = MockThinq2Device::new(DEVICE_ID, meta.clone());
        let dev = create(ha.clone(), thinq.clone(), meta);
        (ha, thinq, dev)
    }

    fn prop(ha: &MockHaConnection, key: &str) -> Option<PropertyValue> {
        ha.device(DEVICE_ID)?.properties.get(key).cloned()
    }

    #[test]
    fn start_sends_status_query() {
        let (_, thinq, dev) = make();
        thinq.reset_recorder();
        dev.start();
        assert_eq!(hex_encode(&thinq.outbox()[0]), CLOUD_CMD_START_QUERY);
    }

    #[test]
    fn initial_status_publishes_celsius_config_and_decoded_values() {
        let (ha, thinq, _) = make();
        thinq.emit_data(&hex_decode(SAMPLE_INITIAL));

        let comps = ha.device(DEVICE_ID).unwrap().config.unwrap().components;
        assert_eq!(comps["fridge_setpoint"]["unit_of_measurement"], json!("°C"));
        assert_eq!(comps["fridge_setpoint"]["min"], json!(0));
        assert_eq!(comps["fridge_setpoint"]["max"], json!(6));
        assert_eq!(comps["freezer_setpoint"]["min"], json!(-24));
        assert_eq!(comps["freezer_setpoint"]["max"], json!(-16));
        assert_eq!(comps["express_freeze"]["name"], json!("Express Freeze"));
        assert_eq!(comps["fresh_air_filter"]["name"], json!("Pure N Fresh"));
        assert_eq!(
            comps["fresh_air_filter"]["options"],
            json!(["Off", "Auto", "Power"])
        );
        assert_eq!(
            comps["fresh_air_filter_replace"]["name"],
            json!("Pure N Fresh filter health")
        );

        assert_eq!(prop(&ha, "fridge_setpoint"), Some(PropertyValue::Int(3)));
        assert_eq!(prop(&ha, "freezer_setpoint"), Some(PropertyValue::Int(-18)));
        assert_eq!(prop(&ha, "express_freeze"), Some("OFF".into()));
        assert_eq!(prop(&ha, "fresh_air_filter"), Some("Off".into()));
        assert_eq!(prop(&ha, "fresh_air_filter_replace"), Some("OFF".into()));
        assert_eq!(prop(&ha, "smart_grid"), Some("Seasonal Energy Saver".into()));
        assert_eq!(prop(&ha, "water_filter"), Some("ON".into()));
        assert_eq!(
            prop(&ha, "water_filter_months"),
            Some(PropertyValue::Int(6))
        );
    }

    #[test]
    fn setpoints_express_pure_n_fresh_and_smart_grid_round_trip() {
        let (ha, thinq, dev) = make();
        thinq.emit_data(&hex_decode(SAMPLE_INITIAL));

        let sent = |p: &str, v: &str| {
            thinq.reset_recorder();
            dev.set_property(p, v);
            hex_encode(&thinq.outbox()[0])
        };

        assert_eq!(sent("fridge_setpoint", "2"), CMD_FRIDGE_2C);
        assert_eq!(sent("fridge_setpoint", "3"), CMD_FRIDGE_3C);
        assert_eq!(sent("freezer_setpoint", "-19"), CMD_FREEZER_M19C);
        assert_eq!(sent("freezer_setpoint", "-18"), CMD_FREEZER_M18C);
        assert_eq!(sent("express_freeze", "ON"), CMD_EXPRESS_ON);
        assert_eq!(sent("express_freeze", "OFF"), CMD_EXPRESS_OFF);
        assert_eq!(sent("fresh_air_filter", "Off"), CMD_FRESH_AIR_OFF);
        assert_eq!(sent("fresh_air_filter", "Auto"), CMD_FRESH_AIR_AUTO);
        assert_eq!(sent("smart_grid", "Not In Use"), CMD_SMART_GRID_OFF);

        thinq.emit_data(&hex_decode(DELTA_FRIDGE_2C));
        assert_eq!(prop(&ha, "fridge_setpoint"), Some(PropertyValue::Int(2)));
        thinq.emit_data(&hex_decode(DELTA_FREEZER_M19C));
        assert_eq!(prop(&ha, "freezer_setpoint"), Some(PropertyValue::Int(-19)));
        thinq.emit_data(&hex_decode(DELTA_EXPRESS_ON));
        assert_eq!(prop(&ha, "express_freeze"), Some("ON".into()));
        thinq.emit_data(&hex_decode(DELTA_EXPRESS_OFF));
        assert_eq!(prop(&ha, "express_freeze"), Some("OFF".into()));
        thinq.emit_data(&hex_decode(DELTA_FRESH_AIR_AUTO));
        assert_eq!(prop(&ha, "fresh_air_filter"), Some("Auto".into()));
        thinq.emit_data(&hex_decode(DELTA_FRESH_AIR_POWER));
        assert_eq!(prop(&ha, "fresh_air_filter"), Some("Power".into()));
        thinq.emit_data(&hex_decode(DELTA_FRESH_AIR_OFF));
        assert_eq!(prop(&ha, "fresh_air_filter"), Some("Off".into()));
        thinq.emit_data(&hex_decode(DELTA_SMART_GRID_OFF));
        assert_eq!(prop(&ha, "smart_grid"), Some("Not In Use".into()));
        thinq.emit_data(&hex_decode(DELTA_SMART_GRID_SEASONAL));
        assert_eq!(prop(&ha, "smart_grid"), Some("Seasonal Energy Saver".into()));
    }

    #[test]
    fn per_compartment_10a8_doors_and_10ec_closed_resync() {
        let (ha, thinq, _) = make();
        thinq.emit_data(&hex_decode(FRIDGE_DOOR_OPEN));
        thinq.emit_data(&hex_decode(DELTA_DOOR_OPEN));
        assert_eq!(prop(&ha, "fridge_door"), Some("ON".into()));
        assert_eq!(prop(&ha, "freezer_door"), None);
        thinq.emit_data(&hex_decode(FRIDGE_DOOR_CLOSED));
        assert_eq!(prop(&ha, "fridge_door"), Some("OFF".into()));

        thinq.emit_data(&hex_decode(FREEZER_DOOR_OPEN));
        assert_eq!(prop(&ha, "freezer_door"), Some("ON".into()));
        thinq.emit_data(&hex_decode(FREEZER_DOOR_CLOSED));
        assert_eq!(prop(&ha, "freezer_door"), Some("OFF".into()));

        thinq.emit_data(&hex_decode(FRIDGE_DOOR_OPEN));
        thinq.emit_data(&hex_decode(FREEZER_DOOR_OPEN));
        thinq.emit_data(&hex_decode(DELTA_DOORS_CLOSED));
        assert_eq!(prop(&ha, "fridge_door"), Some("OFF".into()));
        assert_eq!(prop(&ha, "freezer_door"), Some("OFF".into()));
    }
}
