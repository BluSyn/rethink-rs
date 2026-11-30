//! 2REF12EICDA_2 fridge (AABB, 26-byte status).
//!
//! Uses nonlinear Celsius setpoint tables, linear Fahrenheit (`44 - input` / `6 - input`),
//! `ice_plus`, `door`, `display_lock`, `sabbath_mode`, `craft_ice_mode` (`3 balls` / `6 balls`),
//! and 41-byte `F0 17` commands. Port of upstream PR #353.

use crate::device_trait::DeviceHandler;
use crate::devices::washer_ctrl::request_fridge_status;
use crate::fridge_common::{
    freezer_range, fridge_range, pack_status, status_get, unpack_status, Status, TemperatureUnit,
    CMD_F017,
};
use rethink_core::device_base::{default_config, process_common_status, AabbDeviceCore};
use rethink_core::{HaConnection, Metadata, PropertyValue, Thinq2Device};
use rethink_util::sync::Mutex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;

const STATUS_LENGTH: usize = 26;
const COMMAND_LENGTH: usize = 41;

const FRIDGE_TEMP_C: &[(u8, i64)] = &[
    (1, 7),
    (2, 6),
    (3, 5),
    (5, 4),
    (7, 3),
    (9, 2),
    (11, 1),
];

const FREEZER_TEMP_C: &[(u8, i64)] = &[
    (1, -15),
    (3, -16),
    (5, -17),
    (7, -18),
    (9, -19),
    (10, -20),
    (11, -21),
    (12, -22),
    (13, -23),
];

const CRAFT_ICE_OPTIONS: &[(u8, &str)] = &[(1, "3 balls"), (2, "6 balls")];

fn decode_fridge_temp(unit: TemperatureUnit, raw: u8) -> Option<i64> {
    match unit {
        TemperatureUnit::F => Some(44 - i64::from(raw)),
        TemperatureUnit::C => FRIDGE_TEMP_C
            .iter()
            .find(|(code, _)| *code == raw)
            .map(|(_, temp)| *temp),
    }
}

fn decode_freezer_temp(unit: TemperatureUnit, raw: u8) -> Option<i64> {
    match unit {
        TemperatureUnit::F => Some(6 - i64::from(raw)),
        TemperatureUnit::C => FREEZER_TEMP_C
            .iter()
            .find(|(code, _)| *code == raw)
            .map(|(_, temp)| *temp),
    }
}

fn encode_fridge_temp(unit: TemperatureUnit, temp: f64) -> Option<u8> {
    match unit {
        TemperatureUnit::F => Some((44.0 - temp) as u8),
        TemperatureUnit::C => FRIDGE_TEMP_C
            .iter()
            .find(|(_, c)| *c as f64 == temp)
            .map(|(code, _)| *code),
    }
}

fn encode_freezer_temp(unit: TemperatureUnit, temp: f64) -> Option<u8> {
    match unit {
        TemperatureUnit::F => Some((6.0 - temp) as u8),
        TemperatureUnit::C => FREEZER_TEMP_C
            .iter()
            .find(|(_, c)| *c as f64 == temp)
            .map(|(code, _)| *code),
    }
}

fn components(unit: TemperatureUnit) -> HashMap<String, Value> {
    let (fu, fmin, fmax) = fridge_range(unit);
    let (zu, zmin, zmax) = freezer_range(unit);
    let craft_options: Vec<&str> = CRAFT_ICE_OPTIONS.iter().map(|(_, label)| *label).collect();
    [
        (
            "fridge_setpoint",
            json!({
                "platform": "number",
                "device_class": "temperature",
                "unique_id": "$deviceid-fridge_setpoint",
                "state_topic": "$this/fridge_setpoint",
                "command_topic": "$this/fridge_setpoint/set",
                "name": "Fridge temperature",
                "unit_of_measurement": fu,
                "min": fmin,
                "max": fmax,
            }),
        ),
        (
            "freezer_setpoint",
            json!({
                "platform": "number",
                "device_class": "temperature",
                "unique_id": "$deviceid-freezer_setpoint",
                "state_topic": "$this/freezer_setpoint",
                "command_topic": "$this/freezer_setpoint/set",
                "name": "Freezer temperature",
                "unit_of_measurement": zu,
                "min": zmin,
                "max": zmax,
            }),
        ),
        (
            "ice_plus",
            json!({
                "platform": "switch",
                "icon": "mdi:snowflake",
                "unique_id": "$deviceid-ice_plus",
                "state_topic": "$this/ice_plus",
                "command_topic": "$this/ice_plus/set",
                "name": "Ice Plus",
                "payload_on": "ON",
                "payload_off": "OFF",
            }),
        ),
        (
            "door",
            json!({
                "platform": "binary_sensor",
                "device_class": "door",
                "unique_id": "$deviceid-door",
                "state_topic": "$this/door",
                "name": "Door",
            }),
        ),
        (
            "display_lock",
            json!({
                "platform": "binary_sensor",
                "icon": "mdi:lock",
                "unique_id": "$deviceid-display_lock",
                "state_topic": "$this/display_lock",
                "name": "Display Lock",
            }),
        ),
        (
            "sabbath_mode",
            json!({
                "platform": "switch",
                "icon": "mdi:lightbulb-off",
                "unique_id": "$deviceid-sabbath_mode",
                "state_topic": "$this/sabbath_mode",
                "command_topic": "$this/sabbath_mode/set",
                "name": "Sabbath Mode",
                "payload_on": "ON",
                "payload_off": "OFF",
            }),
        ),
        (
            "craft_ice_mode",
            json!({
                "platform": "select",
                "icon": "mdi:tray-full",
                "unique_id": "$deviceid-craft_ice_mode",
                "state_topic": "$this/craft_ice_mode",
                "command_topic": "$this/craft_ice_mode/set",
                "name": "Craft Ice Mode",
                "options": craft_options,
            }),
        ),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect()
}

pub struct Device {
    core: Arc<AabbDeviceCore>,
    meta: Metadata,
    unit: Mutex<Option<TemperatureUnit>>,
}

impl Device {
    pub fn new(
        ha: Arc<dyn HaConnection>,
        thinq: Arc<dyn Thinq2Device>,
        meta: Metadata,
    ) -> Arc<Self> {
        let core = AabbDeviceCore::new(ha, thinq.clone());
        let this = Arc::new(Self {
            core: core.clone(),
            meta,
            unit: Mutex::new(None),
        });
        let dev = this.clone();
        thinq.on_data(Box::new(move |data| {
            if let Some(inner) = dev.core.process_data_envelope(data) {
                if let Some(cur) = process_common_status(inner, 0x10, STATUS_LENGTH) {
                    dev.process_status(cur);
                }
            }
        }));
        this
    }

    fn set_temperature_unit(&self, unit: TemperatureUnit) {
        {
            let mut cur = self.unit.lock();
            if *cur == Some(unit) {
                return;
            }
            *cur = Some(unit);
        }
        let mut config = default_config(&self.meta, Some(json!({"name": "LG Fridge"})));
        config.components = components(unit);
        self.core.set_config(config);
    }

    fn process_status(&self, cur: &[u8]) {
        let status = unpack_status(cur);
        let unit = if status_get(&status, "tempUnit") != 0 {
            TemperatureUnit::C
        } else {
            TemperatureUnit::F
        };
        self.set_temperature_unit(unit);

        self.core.publish_property(
            "fridge_setpoint",
            decode_fridge_temp(unit, status_get(&status, "fridgeSetpoint"))
                .map_or_else(|| "None".into(), PropertyValue::Int),
        );
        self.core.publish_property(
            "freezer_setpoint",
            decode_freezer_temp(unit, status_get(&status, "freezerSetpoint"))
                .map_or_else(|| "None".into(), PropertyValue::Int),
        );
        self.core
            .publish_on_off("ice_plus", status_get(&status, "expressFreeze") == 2);
        self.core
            .publish_on_off("door", status_get(&status, "anyDoorOpen") == 1);
        self.core
            .publish_on_off("display_lock", status_get(&status, "displayLock") == 1);
        self.core
            .publish_on_off("sabbath_mode", status_get(&status, "sabbathMode") == 1);
        let craft_code = status_get(&status, "craftIce");
        let craft_label = CRAFT_ICE_OPTIONS
            .iter()
            .find(|(code, _)| *code == craft_code)
            .map_or("None", |(_, label)| *label);
        self.core
            .publish_property("craft_ice_mode", craft_label.into());
    }

    fn send_setting(&self, setting: &Status) {
        let mut payload = Vec::with_capacity(2 + COMMAND_LENGTH);
        payload.extend_from_slice(&CMD_F017);
        payload.extend_from_slice(&pack_status(setting, COMMAND_LENGTH));
        self.core.send(&payload);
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
    fn set_property(&self, prop: &str, value: &str) {
        let unit = self.unit.lock().unwrap_or(TemperatureUnit::C);
        let mut setting = Status::new();
        setting.insert("tempUnit", u8::from(unit == TemperatureUnit::C));
        match prop {
            "fridge_setpoint" => {
                if let Some(raw) = crate::js::number(value).and_then(|n| encode_fridge_temp(unit, n))
                {
                    setting.insert("fridgeSetpoint", raw);
                }
                self.send_setting(&setting);
            }
            "freezer_setpoint" => {
                if let Some(raw) =
                    crate::js::number(value).and_then(|n| encode_freezer_temp(unit, n))
                {
                    setting.insert("freezerSetpoint", raw);
                }
                self.send_setting(&setting);
            }
            "ice_plus" => {
                setting.insert("expressFreeze", if value == "ON" { 2 } else { 1 });
                self.send_setting(&setting);
            }
            "sabbath_mode" => {
                setting.insert("sabbathMode", u8::from(value == "ON"));
                self.send_setting(&setting);
            }
            "craft_ice_mode" => {
                if let Some((code, _)) = CRAFT_ICE_OPTIONS.iter().find(|(_, l)| *l == value) {
                    setting.insert("craftIce", *code);
                }
                self.send_setting(&setting);
            }
            _ => {}
        }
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
    const SAMPLE_INITIAL: &str = "AA3A10EC0208080104020601000000FFFFFF00FFFF00FFFFFFFFFFFFFF020208080104020600000000FFFFFF00FFFF00FFFFFFFFFFFFFF025EBB";
    const SAMPLE_DELTA_DOOR_OPEN: &str = "AA3A10EC0208080104020600000000FFFFFF00FFFF00FFFFFFFFFFFFFF020208080104020601000000FFFFFF00FFFF00FFFFFFFFFFFFFF025EBB";
    const SAMPLE_DELTA_FRIDGE_42F: &str = "AA3A10EC0208080104020600000000FFFFFF00FFFF00FFFFFFFFFFFFFF020202080104020600000000FFFFFF00FFFF00FFFFFFFFFFFFFF0251BB";
    const SAMPLE_DELTA_ICE_PLUS: &str = "AA3A10EC0208080104020600000000FFFFFF00FFFF00FFFFFFFFFFFFFF020208080204020600000000FFFFFF00FFFF00FFFFFFFFFFFFFF025EBB";
    const SAMPLE_DELTA_DISPLAY_LOCK: &str = "AA3A10EC0208080204020600000000FFFFFF00FFFF00FFFFFFFFFFFFFF020208080204020600000001FFFFFF00FFFF00FFFFFFFFFFFFFF0258BB";
    const SAMPLE_DELTA_SABBATH: &str = "AA3A10EC0208080204020600000001FFFFFF00FFFF00FFFFFFFFFFFFFF020208080104020600000000FFFFFF01FFFF00FFFFFFFFFFFFFF0258BB";
    const SAMPLE_DELTA_CRAFT_ICE: &str = "AA3A10EC0208080104020600000000FFFFFF00FFFF00FFFFFFFFFFFFFF020208080104020600000000FFFFFF00FFFF00FFFFFFFFFFFFFF015CBB";

    fn make() -> (Arc<MockHaConnection>, Arc<MockThinq2Device>, Arc<Device>) {
        let ha = MockHaConnection::new();
        let meta = Metadata::new("2REF12EICDA_2", "2REF12EICDA_2", "1.0");
        let thinq = MockThinq2Device::new(DEVICE_ID, meta.clone());
        let dev = Device::new(ha.clone(), thinq.clone(), meta);
        (ha, thinq, dev)
    }

    fn prop(ha: &MockHaConnection, key: &str) -> Option<String> {
        ha.device(DEVICE_ID)?
            .properties
            .get(key)
            .map(|v| v.as_string())
    }

    #[test]
    fn config_waits_for_status_and_publishes_fahrenheit_fields() {
        let (ha, thinq, _) = make();
        assert!(ha.device(DEVICE_ID).is_none());
        thinq.emit_data(&hex_decode(SAMPLE_INITIAL));
        let comps = ha.device(DEVICE_ID).unwrap().config.unwrap().components;
        assert_eq!(comps["fridge_setpoint"]["unit_of_measurement"], json!("°F"));
        assert_eq!(comps["fridge_setpoint"]["min"], json!(33));
        assert_eq!(comps["fridge_setpoint"]["max"], json!(43));
        assert_eq!(comps["freezer_setpoint"]["min"], json!(-7));
        assert_eq!(comps["freezer_setpoint"]["max"], json!(5));
        assert_eq!(
            comps["craft_ice_mode"]["options"],
            json!(["3 balls", "6 balls"])
        );

        assert_eq!(prop(&ha, "fridge_setpoint").as_deref(), Some("36"));
        assert_eq!(prop(&ha, "freezer_setpoint").as_deref(), Some("-2"));
        assert_eq!(prop(&ha, "ice_plus").as_deref(), Some("OFF"));
        assert_eq!(prop(&ha, "sabbath_mode").as_deref(), Some("OFF"));
        assert_eq!(prop(&ha, "display_lock").as_deref(), Some("OFF"));
        assert_eq!(prop(&ha, "craft_ice_mode").as_deref(), Some("6 balls"));
        assert_eq!(prop(&ha, "door").as_deref(), Some("OFF"));
    }

    #[test]
    fn deltas_decode_door_ice_plus_display_lock_sabbath_fridge_and_craft_ice() {
        let (ha, thinq, _) = make();
        thinq.emit_data(&hex_decode(SAMPLE_DELTA_DOOR_OPEN));
        assert_eq!(prop(&ha, "door").as_deref(), Some("ON"));
        assert_eq!(prop(&ha, "fridge_setpoint").as_deref(), Some("36"));

        thinq.emit_data(&hex_decode(SAMPLE_DELTA_ICE_PLUS));
        assert_eq!(prop(&ha, "ice_plus").as_deref(), Some("ON"));

        thinq.emit_data(&hex_decode(SAMPLE_DELTA_DISPLAY_LOCK));
        assert_eq!(prop(&ha, "display_lock").as_deref(), Some("ON"));

        thinq.emit_data(&hex_decode(SAMPLE_DELTA_SABBATH));
        assert_eq!(prop(&ha, "sabbath_mode").as_deref(), Some("ON"));

        thinq.emit_data(&hex_decode(SAMPLE_DELTA_FRIDGE_42F));
        assert_eq!(prop(&ha, "fridge_setpoint").as_deref(), Some("42"));

        thinq.emit_data(&hex_decode(SAMPLE_DELTA_CRAFT_ICE));
        assert_eq!(prop(&ha, "craft_ice_mode").as_deref(), Some("3 balls"));
    }

    #[test]
    fn celsius_nonlinear_tables_decode_and_encode() {
        let (ha, thinq, dev) = make();
        let mut payload = vec![0x10, 0xeb];
        let mut rec = vec![0xffu8; STATUS_LENGTH];
        rec[0] = 2;
        rec[1] = 5; // 4 °C
        rec[2] = 3; // -16 °C
        rec[8] = 1; // Celsius
        rec[25] = 1; // 3 balls
        payload.extend_from_slice(&rec);
        thinq.emit_data(&wrap_aabb(&payload));
        assert_eq!(prop(&ha, "fridge_setpoint").as_deref(), Some("4"));
        assert_eq!(prop(&ha, "freezer_setpoint").as_deref(), Some("-16"));

        thinq.reset_recorder();
        dev.set_property("freezer_setpoint", "-18");
        let pkt = &thinq.outbox()[0];
        assert_eq!(pkt[2], 0xf0);
        assert_eq!(pkt[3], 0x17);
        assert_eq!(pkt[2 + 2 + 2], 7);
        assert_eq!(pkt[2 + 2 + 8], 1);
    }

    #[test]
    fn start_and_fahrenheit_writes_match_expected_frames() {
        let (_ha, thinq, dev) = make();
        thinq.reset_recorder();
        dev.start();
        assert_eq!(
            hex_encode(&thinq.outbox()[0]),
            "AA0EF0ED1211010000010400EBBB"
        );

        thinq.emit_data(&hex_decode(SAMPLE_INITIAL));
        thinq.reset_recorder();
        dev.set_property("fridge_setpoint", "42");
        let pkt = &thinq.outbox()[0];
        assert_eq!(pkt[2], 0xf0);
        assert_eq!(pkt[3], 0x17);
        assert_eq!(pkt[2 + 2 + 1], 2);
        assert_eq!(pkt[2 + 2 + 8], 0);

        thinq.reset_recorder();
        dev.set_property("freezer_setpoint", "-5");
        assert_eq!(thinq.outbox()[0][2 + 2 + 2], 11);

        thinq.reset_recorder();
        dev.set_property("craft_ice_mode", "3 balls");
        assert_eq!(thinq.outbox()[0][2 + 2 + 25], 1);

        thinq.reset_recorder();
        dev.set_property("does-not-exist", "1");
        assert!(thinq.outbox().is_empty());
    }

    #[test]
    fn ignores_non_aabb_and_unknown_shapes_and_resolves_in_registry() {
        let (ha, thinq, _) = make();
        thinq.emit_data(&hex_decode("001122"));
        thinq.emit_data(&hex_decode("AA08109901020304BB"));
        assert!(ha.device(DEVICE_ID).is_none());
        assert!(crate::registry::t2_factory("2REF12EICDA_2").is_some());
    }
}
