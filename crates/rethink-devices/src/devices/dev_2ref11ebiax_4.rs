//! 2REF11EBIAX_4 — LG LF30S8210S French door refrigerator (read-only).
//!
//! 97-byte class `0x10` status (`10EB`/`10EC`). Fahrenheit setpoints
//! (`fridge = 44 - raw`, `freezer = 6 - raw`), Full-Convert Drawer mode,
//! door, Ice Plus, panel lock, and Cubed Ice. Port of upstream PR #386.

use crate::device_trait::DeviceHandler;
use crate::devices::washer_ctrl::request_fridge_status;
use rethink_core::device_base::{default_config, process_common_status, AabbDeviceCore};
use rethink_core::{HaConnection, Metadata, PropertyValue, Thinq2Device};
use serde_json::json;
use std::sync::Arc;

const STATUS_LENGTH: usize = 97;

fn flex_mode(code: u8) -> &'static str {
    match code {
        1 => "Chilled Wine",
        2 => "Deli/Snacks",
        3 => "Cold Drink",
        4 => "Meat/Seafood",
        5 => "Freezer",
        _ => "Unknown",
    }
}

pub struct Device {
    core: Arc<AabbDeviceCore>,
}

impl Device {
    pub fn new(
        ha: Arc<dyn HaConnection>,
        thinq: Arc<dyn Thinq2Device>,
        meta: Metadata,
    ) -> Arc<Self> {
        let core = AabbDeviceCore::with_auto_ack(ha, thinq.clone(), true);
        let mut cfg = default_config(&meta, Some(json!({"name": "LG Fridge"})));
        cfg.components = [
            (
                "fridge_setpoint".into(),
                json!({
                    "platform": "sensor",
                    "device_class": "temperature",
                    "unique_id": "$deviceid-fridge_setpoint",
                    "state_topic": "$this/fridge_setpoint",
                    "unit_of_measurement": "°F",
                    "name": "Fridge temperature setpoint",
                }),
            ),
            (
                "freezer_setpoint".into(),
                json!({
                    "platform": "sensor",
                    "device_class": "temperature",
                    "unique_id": "$deviceid-freezer_setpoint",
                    "state_topic": "$this/freezer_setpoint",
                    "unit_of_measurement": "°F",
                    "name": "Freezer temperature setpoint",
                }),
            ),
            (
                "flex_setpoint".into(),
                json!({
                    "platform": "sensor",
                    "unique_id": "$deviceid-flex_setpoint",
                    "state_topic": "$this/flex_setpoint",
                    "icon": "mdi:thermometer",
                    "name": "Full-Convert Drawer",
                }),
            ),
            (
                "door".into(),
                json!({
                    "platform": "binary_sensor",
                    "device_class": "door",
                    "unique_id": "$deviceid-door",
                    "state_topic": "$this/door",
                    "name": "Door",
                }),
            ),
            (
                "ice_plus".into(),
                json!({
                    "platform": "binary_sensor",
                    "unique_id": "$deviceid-ice_plus",
                    "state_topic": "$this/ice_plus",
                    "icon": "mdi:snowflake",
                    "name": "Ice Plus",
                }),
            ),
            (
                "panel_lock".into(),
                json!({
                    "platform": "binary_sensor",
                    "unique_id": "$deviceid-panel_lock",
                    "state_topic": "$this/panel_lock",
                    "icon": "mdi:lock",
                    "name": "Control panel locked",
                }),
            ),
            (
                "cubed_ice".into(),
                json!({
                    "platform": "binary_sensor",
                    "unique_id": "$deviceid-cubed_ice",
                    "state_topic": "$this/cubed_ice",
                    "icon": "mdi:ice-cube",
                    "name": "Cubed Ice",
                }),
            ),
        ]
        .into_iter()
        .collect();
        core.set_config(cfg);

        let this = Arc::new(Self { core });
        let dev = this.clone();
        thinq.on_data(Box::new(move |data| {
            if let Some(inner) = dev.core.process_data_envelope(data) {
                if let Some(status) = process_common_status(inner, 0x10, STATUS_LENGTH) {
                    dev.process_status(status);
                }
            }
        }));
        this
    }

    fn process_status(&self, status: &[u8]) {
        if status.len() != STATUS_LENGTH {
            return;
        }
        // Fahrenheit mode only, pending Celsius validation.
        if status[8] == 0 {
            if status[1] != 0xff {
                self.core.publish_property(
                    "fridge_setpoint",
                    PropertyValue::Int(44 - i64::from(status[1])),
                );
            }
            if status[2] != 0xff {
                self.core.publish_property(
                    "freezer_setpoint",
                    PropertyValue::Int(6 - i64::from(status[2])),
                );
            }
        }
        if status[3] == 1 || status[3] == 2 {
            self.core.publish_on_off("ice_plus", status[3] == 2);
        }
        if status[7] == 0 || status[7] == 1 {
            self.core.publish_on_off("door", status[7] == 1);
        }
        if status[10] == 1 || status[10] == 2 {
            self.core.publish_on_off("panel_lock", status[10] == 2);
        }
        self.core
            .publish_property("flex_setpoint", flex_mode(status[13]).into());
        if status[96] == 0 || status[96] == 1 {
            self.core.publish_on_off("cubed_ice", status[96] == 1);
        }
    }
}

impl DeviceHandler for Device {
    fn id(&self) -> &str {
        &self.core.id
    }
    fn start(&self) {
        request_fridge_status(&self.core);
    }
    fn drop_device(&self) {
        self.core.drop_device();
    }
    fn set_property(&self, _prop: &str, _value: &str) {
        // Read-only.
    }
    fn publish_config(&self) {
        self.core.republish_config();
    }
}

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
    use rethink_core::{hex_decode, hex_encode, wrap_aabb, MockHaConnection, MockThinq2Device};

    const DEVICE_ID: &str = "test-id";
    const MODEL_ID: &str = "2REF11EBIAX_4";

    const SAMPLE_INITIAL: &str = "AA6710EB02060601FF020400000001FFFF0300FFFF00FFFFFFFFFFFFFF02000101010000FF02FFFF58FFFFFF01FF00FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF0078FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF0005FFFFFFFFFFFFFFFFFFFF01EABB";

    fn make() -> (Arc<MockHaConnection>, Arc<MockThinq2Device>, Arc<dyn DeviceHandler>) {
        let ha = MockHaConnection::new();
        let meta = Metadata::new(MODEL_ID, MODEL_ID, "");
        let thinq = MockThinq2Device::new(DEVICE_ID, meta.clone());
        let dev = create(ha.clone(), thinq.clone(), meta);
        (ha, thinq, dev)
    }

    fn prop(ha: &MockHaConnection, k: &str) -> Option<PropertyValue> {
        ha.device(DEVICE_ID)?.properties.get(k).cloned()
    }

    #[test]
    fn initial_status_deltas_and_read_only_enforcement() {
        let (ha, thinq, dev) = make();
        let comps = ha.device(DEVICE_ID).unwrap().config.unwrap().components;
        assert_eq!(comps.len(), 7);
        for c in comps.values() {
            assert!(c.get("command_topic").is_none());
        }

        thinq.emit_data(&hex_decode(SAMPLE_INITIAL));
        assert_eq!(prop(&ha, "fridge_setpoint"), Some(PropertyValue::Int(38)));
        assert_eq!(prop(&ha, "freezer_setpoint"), Some(PropertyValue::Int(0)));
        assert_eq!(prop(&ha, "door"), Some("OFF".into()));
        assert_eq!(prop(&ha, "ice_plus"), Some("OFF".into()));
        assert_eq!(prop(&ha, "panel_lock"), Some("OFF".into()));
        assert_eq!(prop(&ha, "cubed_ice"), Some("ON".into()));
        assert_eq!(prop(&ha, "flex_setpoint"), Some("Cold Drink".into()));

        // Delta with changed setpoints, door open, panel locked, Freezer drawer, cubed ice off
        let base = &hex_decode(SAMPLE_INITIAL)[4..101];
        let mut changed = base.to_vec();
        changed[1] = 7;
        changed[2] = 7;
        changed[3] = 2;
        changed[7] = 1;
        changed[10] = 2;
        changed[13] = 5;
        changed[96] = 0;
        let mut body = vec![0x10, 0xec];
        body.extend_from_slice(base);
        body.extend_from_slice(&changed);
        thinq.emit_data(&wrap_aabb(&body));

        assert_eq!(prop(&ha, "fridge_setpoint"), Some(PropertyValue::Int(37)));
        assert_eq!(prop(&ha, "freezer_setpoint"), Some(PropertyValue::Int(-1)));
        assert_eq!(prop(&ha, "ice_plus"), Some("ON".into()));
        assert_eq!(prop(&ha, "door"), Some("ON".into()));
        assert_eq!(prop(&ha, "panel_lock"), Some("ON".into()));
        assert_eq!(prop(&ha, "flex_setpoint"), Some("Freezer".into()));
        assert_eq!(prop(&ha, "cubed_ice"), Some("OFF".into()));

        thinq.reset_recorder();
        dev.start();
        assert_eq!(hex_encode(&thinq.outbox()[0]), "AA0EF0ED1211010000010400EBBB");

        thinq.reset_recorder();
        dev.set_property("fridge_setpoint", "37");
        assert!(thinq.outbox().is_empty());
    }
}
