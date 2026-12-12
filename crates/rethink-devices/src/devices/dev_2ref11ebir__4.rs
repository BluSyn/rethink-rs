//! 2REF11EBIR__4 — LG LF21G6200S 3-door counter-depth French door refrigerator.
//!
//! 65-byte class `0x10` status (`10EB`/`10EC`), `10C5` door usage, `103E` energy,
//! and 120-byte `F017` commands with `COMMAND_FIXED` bytes matching `2REF11EIDG__4`.
//! `auto_ack` is enabled for `0x0A` telemetry envelopes. Port of upstream PR #372.

use crate::device_trait::DeviceHandler;
use crate::devices::washer_ctrl::request_fridge_status;
use crate::fridge_common::{status_get, unpack_status, TemperatureUnit};
use rethink_core::device_base::{default_config, process_common_status, AabbDeviceCore};
use rethink_core::{HaConnection, Metadata, PropertyValue, Thinq2Device};
use rethink_util::sync::Mutex;
use serde_json::json;
use std::sync::Arc;

const STATUS_LENGTH: usize = 65;
const COMMAND_LENGTH: usize = 120;

const COMMAND_FIXED: &[(usize, u8)] = &[
    (21, 0x00),
    (22, 0x00),
    (23, 0x00),
    (26, 0x00),
    (31, 0x00),
    (41, 0x00),
    (45, 0x1e),
    (70, 0x0a),
    (102, 0x00),
];

const ICE_MAKER_STATUS: usize = 33;
const WATER_FILTER: usize = 36;
const BUTTON_SOUND: usize = 40;
const NOTIFICATION_SOUND: usize = 42;

const DOOR_OPENINGS_RECORD: u8 = 0x01;
const DOOR_OPEN_TIME_RECORD: u8 = 0x11;

const ICE_MAKER_STATES: &[(u8, &str)] = &[(0, "Off"), (1, "Ice Making"), (2, "Full")];
const SMART_GRID_OPTIONS: &[(u8, &str)] = &[
    (0, "Not In Use"),
    (2, "Seasonal Energy Saver"),
    (3, "Peak Energy Saver"),
];
const NOTIFICATION_SOUNDS: &[(u8, &str)] = &[
    (0, "Default"),
    (1, "Melody 1"),
    (2, "Melody 2"),
    (3, "Melody 3"),
    (4, "Melody 4"),
];

const FRIDGE_F: &[(u8, i64)] = &[
    (1, 43),
    (2, 42),
    (3, 41),
    (4, 40),
    (5, 39),
    (6, 38),
    (7, 37),
    (8, 36),
    (9, 35),
    (10, 34),
    (11, 33),
];
const FREEZER_F: &[(u8, i64)] = &[
    (1, 5),
    (2, 4),
    (3, 3),
    (4, 2),
    (5, 1),
    (6, 0),
    (7, -1),
    (8, -2),
    (9, -3),
    (10, -4),
    (11, -5),
    (12, -6),
    (13, -7),
];
const FRIDGE_C: &[(u8, i64)] = &[
    (1, 7),
    (2, 6),
    (3, 5),
    (5, 4),
    (7, 3),
    (9, 2),
    (11, 1),
];
const FREEZER_C: &[(u8, i64)] = &[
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

fn tables(unit: TemperatureUnit) -> (&'static [(u8, i64)], &'static [(u8, i64)]) {
    match unit {
        TemperatureUnit::F => (FRIDGE_F, FREEZER_F),
        TemperatureUnit::C => (FRIDGE_C, FREEZER_C),
    }
}

fn lookup(table: &[(u8, i64)], raw: u8) -> Option<i64> {
    table.iter().find(|(k, _)| *k == raw).map(|(_, v)| *v)
}

fn inverse(table: &[(u8, i64)], val: f64) -> Option<u8> {
    table
        .iter()
        .find(|(_, v)| *v as f64 == val)
        .map(|(k, _)| *k)
}

fn range_ends(table: &[(u8, i64)]) -> (i64, i64) {
    let mut min = i64::MAX;
    let mut max = i64::MIN;
    for (_, v) in table {
        min = min.min(*v);
        max = max.max(*v);
    }
    (min, max)
}

fn label(table: &[(u8, &'static str)], code: u8) -> Option<&'static str> {
    table.iter().find(|(k, _)| *k == code).map(|(_, l)| *l)
}

fn code_of(table: &[(u8, &str)], name: &str) -> Option<u8> {
    table.iter().find(|(_, l)| *l == name).map(|(k, _)| *k)
}

fn options(table: &[(u8, &'static str)]) -> Vec<&'static str> {
    table.iter().map(|(_, l)| *l).collect()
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
        let core = AabbDeviceCore::with_auto_ack(ha, thinq.clone(), true);
        let this = Arc::new(Self {
            core: core.clone(),
            meta,
            unit: Mutex::new(None),
        });
        let dev = this.clone();
        thinq.on_data(Box::new(move |data| {
            if let Some(inner) = dev.core.process_data_envelope(data) {
                dev.process_aabb(inner);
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
        let (fridge, freezer) = tables(unit);
        let (fridge_min, fridge_max) = range_ends(fridge);
        let (freezer_min, freezer_max) = range_ends(freezer);
        let uom = match unit {
            TemperatureUnit::F => "°F",
            TemperatureUnit::C => "°C",
        };
        let mut cfg = default_config(&self.meta, Some(json!({"name": "LG Fridge"})));
        cfg.components = [
            (
                "fridge_setpoint".into(),
                json!({
                    "platform": "number",
                    "device_class": "temperature",
                    "unique_id": "$deviceid-fridge_setpoint",
                    "state_topic": "$this/fridge_setpoint",
                    "command_topic": "$this/fridge_setpoint/set",
                    "name": "Fridge temperature",
                    "unit_of_measurement": uom,
                    "min": fridge_min,
                    "max": fridge_max,
                }),
            ),
            (
                "freezer_setpoint".into(),
                json!({
                    "platform": "number",
                    "device_class": "temperature",
                    "unique_id": "$deviceid-freezer_setpoint",
                    "state_topic": "$this/freezer_setpoint",
                    "command_topic": "$this/freezer_setpoint/set",
                    "name": "Freezer temperature",
                    "unit_of_measurement": uom,
                    "min": freezer_min,
                    "max": freezer_max,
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
                "ice_maker".into(),
                json!({
                    "platform": "sensor",
                    "device_class": "enum",
                    "icon": "mdi:cube-outline",
                    "unique_id": "$deviceid-ice_maker",
                    "state_topic": "$this/ice_maker",
                    "name": "Ice Maker",
                    "options": options(ICE_MAKER_STATES),
                }),
            ),
            (
                "sabbath_mode".into(),
                json!({
                    "platform": "switch",
                    "icon": "mdi:candle",
                    "unique_id": "$deviceid-sabbath_mode",
                    "state_topic": "$this/sabbath_mode",
                    "command_topic": "$this/sabbath_mode/set",
                    "name": "Sabbath Mode",
                    "payload_on": "ON",
                    "payload_off": "OFF",
                }),
            ),
            (
                "smart_learner".into(),
                json!({
                    "platform": "switch",
                    "icon": "mdi:brain",
                    "unique_id": "$deviceid-smart_learner",
                    "state_topic": "$this/smart_learner",
                    "command_topic": "$this/smart_learner/set",
                    "name": "Smart Learner",
                    "payload_on": "ON",
                    "payload_off": "OFF",
                }),
            ),
            (
                "smart_grid".into(),
                json!({
                    "platform": "select",
                    "icon": "mdi:transmission-tower",
                    "unique_id": "$deviceid-smart_grid",
                    "state_topic": "$this/smart_grid",
                    "command_topic": "$this/smart_grid/set",
                    "name": "Smart Grid",
                    "options": options(SMART_GRID_OPTIONS),
                }),
            ),
            (
                "water_filter".into(),
                json!({
                    "platform": "sensor",
                    "icon": "mdi:water-check",
                    "unique_id": "$deviceid-water_filter",
                    "state_topic": "$this/water_filter",
                    "unit_of_measurement": "%",
                    "state_class": "measurement",
                    "name": "Water filter",
                }),
            ),
            (
                "water_filter_reset".into(),
                json!({
                    "platform": "button",
                    "icon": "mdi:restore",
                    "unique_id": "$deviceid-water_filter_reset",
                    "command_topic": "$this/water_filter_reset/set",
                    "payload_press": "",
                    "name": "Reset water filter",
                }),
            ),
            (
                "button_sound".into(),
                json!({
                    "platform": "switch",
                    "icon": "mdi:volume-high",
                    "unique_id": "$deviceid-button_sound",
                    "state_topic": "$this/button_sound",
                    "command_topic": "$this/button_sound/set",
                    "name": "Button sound",
                    "payload_on": "ON",
                    "payload_off": "OFF",
                }),
            ),
            (
                "notification_sound".into(),
                json!({
                    "platform": "select",
                    "icon": "mdi:music-note",
                    "unique_id": "$deviceid-notification_sound",
                    "state_topic": "$this/notification_sound",
                    "command_topic": "$this/notification_sound/set",
                    "name": "Notification sound",
                    "options": options(NOTIFICATION_SOUNDS),
                }),
            ),
            (
                "door_openings".into(),
                json!({
                    "platform": "sensor",
                    "icon": "mdi:door-open",
                    "unique_id": "$deviceid-door_openings",
                    "state_topic": "$this/door_openings",
                    "state_class": "total_increasing",
                    "name": "Door openings",
                }),
            ),
            (
                "door_open_time".into(),
                json!({
                    "platform": "sensor",
                    "device_class": "duration",
                    "unique_id": "$deviceid-door_open_time",
                    "state_topic": "$this/door_open_time",
                    "unit_of_measurement": "s",
                    "state_class": "total_increasing",
                    "name": "Door open time",
                }),
            ),
            (
                "energy".into(),
                json!({
                    "platform": "sensor",
                    "device_class": "energy",
                    "state_class": "total_increasing",
                    "unique_id": "$deviceid-energy",
                    "state_topic": "$this/energy",
                    "unit_of_measurement": "Wh",
                    "icon": "mdi:lightning-bolt",
                    "name": "Energy",
                }),
            ),
        ]
        .into_iter()
        .collect();
        self.core.set_config(cfg);
    }

    fn process_aabb(&self, buf: &[u8]) {
        if let Some(cur) = process_common_status(buf, 0x10, STATUS_LENGTH) {
            self.process_status(cur);
            return;
        }
        if buf.len() >= 4 && buf[0] == 0x10 && buf[1] == 0xc5 {
            self.process_usage(&buf[2..]);
        } else if buf.len() == 7 && buf[0] == 0x10 && buf[1] == 0x3e {
            let accum = u16::from_be_bytes([buf[4], buf[5]]);
            self.core
                .publish_property("energy", PropertyValue::Int(i64::from(accum)));
        }
    }

    fn process_status(&self, cur: &[u8]) {
        let status = unpack_status(cur);
        let unit = if status_get(&status, "tempUnit") != 0 {
            TemperatureUnit::C
        } else {
            TemperatureUnit::F
        };
        self.set_temperature_unit(unit);

        let (fridge, freezer) = tables(unit);
        if let Some(t) = lookup(fridge, status_get(&status, "fridgeSetpoint")) {
            self.core
                .publish_property("fridge_setpoint", PropertyValue::Int(t));
        }
        if let Some(t) = lookup(freezer, status_get(&status, "freezerSetpoint")) {
            self.core
                .publish_property("freezer_setpoint", PropertyValue::Int(t));
        }
        self.core
            .publish_on_off("door", status_get(&status, "anyDoorOpen") == 1);
        self.core
            .publish_on_off("ice_plus", status_get(&status, "expressFreeze") == 2);
        if let Some(v) = label(ICE_MAKER_STATES, cur[ICE_MAKER_STATUS]) {
            self.core.publish_property("ice_maker", v.into());
        }
        self.core
            .publish_on_off("sabbath_mode", status_get(&status, "sabbathMode") == 1);
        self.core
            .publish_on_off("smart_learner", status_get(&status, "smartCare") == 1);
        if let Some(v) = label(SMART_GRID_OPTIONS, status_get(&status, "smartSaving")) {
            self.core.publish_property("smart_grid", v.into());
        }
        self.core.publish_property(
            "water_filter",
            PropertyValue::Int(i64::from(cur[WATER_FILTER])),
        );
        self.core
            .publish_on_off("button_sound", cur[BUTTON_SOUND] == 1);
        if let Some(v) = label(NOTIFICATION_SOUNDS, cur[NOTIFICATION_SOUND]) {
            self.core.publish_property("notification_sound", v.into());
        }
    }

    fn process_usage(&self, report: &[u8]) {
        if report.len() < 2 {
            return;
        }
        let count = usize::from(report[1]);
        for i in 0..count {
            let start = 2 + i * 6;
            let Some(rec) = report.get(start..start + 6) else {
                return;
            };
            let total = u16::from_be_bytes([rec[4], rec[5]]);
            match rec[0] {
                DOOR_OPENINGS_RECORD => self
                    .core
                    .publish_property("door_openings", PropertyValue::Int(i64::from(total))),
                DOOR_OPEN_TIME_RECORD => self
                    .core
                    .publish_property("door_open_time", PropertyValue::Int(i64::from(total))),
                _ => {}
            }
        }
    }

    fn send_command(&self, fields: &[(usize, u8)]) {
        let mut msg = vec![0xffu8; 2 + COMMAND_LENGTH];
        msg[0] = 0xf0;
        msg[1] = 0x17;
        for &(idx, val) in COMMAND_FIXED {
            msg[2 + idx] = val;
        }
        for &(idx, val) in fields {
            msg[2 + idx] = val;
        }
        self.core.send(&msg);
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
        let unit = self.unit.lock().unwrap_or(TemperatureUnit::F);
        let unit_byte = if unit == TemperatureUnit::C { 1 } else { 0 };
        let (fridge, freezer) = tables(unit);
        match prop {
            "fridge_setpoint" => {
                if let Some(raw) = crate::js::number(value).and_then(|n| inverse(fridge, n)) {
                    self.send_command(&[(1, raw), (8, unit_byte)]);
                }
            }
            "freezer_setpoint" => {
                if let Some(raw) = crate::js::number(value).and_then(|n| inverse(freezer, n)) {
                    self.send_command(&[(2, raw), (8, unit_byte)]);
                }
            }
            "ice_plus" => self.send_command(&[(3, if value == "ON" { 2 } else { 1 })]),
            "smart_grid" => {
                if let Some(code) = code_of(SMART_GRID_OPTIONS, value) {
                    self.send_command(&[(5, code)]);
                }
            }
            "sabbath_mode" => self.send_command(&[(14, u8::from(value == "ON"))]),
            "smart_learner" => self.send_command(&[(17, u8::from(value == "ON"))]),
            "water_filter_reset" => self.send_command(&[(WATER_FILTER, 100)]),
            "button_sound" => self.send_command(&[(BUTTON_SOUND, u8::from(value == "ON"))]),
            "notification_sound" => {
                if let Some(code) = code_of(NOTIFICATION_SOUNDS, value) {
                    self.send_command(&[(NOTIFICATION_SOUND, code)]);
                }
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
    use rethink_core::{hex_decode, hex_encode, MockHaConnection, MockThinq2Device};

    const DEVICE_ID: &str = "test-id";
    const MODEL_ID: &str = "2REF11EBIR__4";

    const FRAME_INITIAL_10EB: &str = "AA4710EB0204070102020600000001FFFFFF00FFFF01FFFFFFFFFFFFFF02990101FF0200FF02FF6400FFFFFF01FF01FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF00780BBB";
    const FRAME_FRIDGE_41: &str = "AA8810EC0204070102020600000001FFFFFF00FFFF01FFFFFFFFFFFFFF029A0101FF0200FF02FF6400FFFFFF01FF01FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF00780203070102020600000001FFFFFF00FFFF01FFFFFFFFFFFFFF029A0101FF0200FF02FF6400FFFFFF01FF01FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF007846BB";
    const FRAME_FREEZER_0: &str = "AA8810EC0204070102020600000001FFFFFF00FFFF01FFFFFFFFFFFFFF029A0101FF0200FF02FF6400FFFFFF01FF01FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF00780204060102020600000001FFFFFF00FFFF01FFFFFFFFFFFFFF029A0101FF0200FF02FF6400FFFFFF01FF01FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF007846BB";
    const FRAME_DOOR_OPEN: &str = "AA8810EC0204070102020600000001FFFFFF00FFFF01FFFFFFFFFFFFFF029A0101FF0200FF02FF6400FFFFFF01FF01FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF00780204070102020601000001FFFFFF00FFFF01FFFFFFFFFFFFFF029A0101FF0200FF02FF6400FFFFFF01FF01FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF007840BB";
    const FRAME_ICE_PLUS_ON: &str = "AA8810EC0204070102020600000001FFFFFF00FFFF01FFFFFFFFFFFFFF029A0101FF0200FF02FF6400FFFFFF01FF01FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF00780204070202020600000001FFFFFF00FFFF01FFFFFFFFFFFFFF029A0101FF0200FF02FF6400FFFFFF01FF01FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF007840BB";
    const FRAME_ICE_MAKER_MAKING: &str = "AA8810EC0204070202020601000001FFFFFF00FFFF01FFFFFFFFFFFFFF029A0103FF0200FF00FF6400FFFFFF01FF01FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF00780204070202020601000001FFFFFF00FFFF01FFFFFFFFFFFFFF029A0105FF0200FF01FF6400FFFFFF01FF01FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF00784FBB";
    const FRAME_SABBATH_ON: &str = "AA8810EC0204070202020601000001FFFFFF00FFFF01FFFFFFFFFFFFFF029A0103FF0200FF02FF6400FFFFFF01FF01FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF00780204070102020601000001FFFFFF01FFFF01FFFFFFFFFFFFFF029A0103FF0200FF00FF6400FFFFFF01FF01FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF00784FBB";
    const FRAME_UNIT_C: &str = "AA8810EC0204070102020601000001FFFFFF00FFFF01FFFFFFFFFFFFFF029A0105FF0200FF01FF6400FFFFFF01FF01FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF00780205070102020601010001FFFFFF00FFFF01FFFFFFFFFFFFFF029A0105FF0200FF01FF6400FFFFFF01FF01FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF00784CBB";
    const FRAME_USAGE: &str = "AA3810C50A0801000200002302000000000003000100000A11000C0001CA120000000000130004000038210000000000220000000000DEBB";

    const APP_FRIDGE_41: &str = "AA7EF017FF03FFFFFFFFFFFF00FFFFFFFFFFFFFFFFFFFFFFFF000000FFFF00FFFFFFFF00FFFFFFFFFFFFFFFFFF00FFFFFF1EFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF0AFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF00FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFB8BB";
    const APP_FREEZER_0: &str = "AA7EF017FFFF06FFFFFFFFFF00FFFFFFFFFFFFFFFFFFFFFFFF000000FFFF00FFFFFFFF00FFFFFFFFFFFFFFFFFF00FFFFFF1EFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF0AFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF00FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFA5BB";
    const APP_ICE_PLUS_ON: &str = "AA7EF017FFFFFF02FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF000000FFFF00FFFFFFFF00FFFFFFFFFFFFFFFFFF00FFFFFF1EFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF0AFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF00FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFBEBB";
    const APP_ICE_PLUS_OFF: &str = "AA7EF017FFFFFF01FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF000000FFFF00FFFFFFFF00FFFFFFFFFFFFFFFFFF00FFFFFF1EFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF0AFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF00FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFBFBB";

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
    fn initial_status_deltas_usage_and_energy_decode() {
        let (ha, thinq, _) = make();
        assert!(ha.device(DEVICE_ID).is_none());

        thinq.emit_data(&hex_decode(FRAME_INITIAL_10EB));
        assert_eq!(prop(&ha, "fridge_setpoint"), Some(PropertyValue::Int(40)));
        assert_eq!(prop(&ha, "freezer_setpoint"), Some(PropertyValue::Int(-1)));
        assert_eq!(prop(&ha, "door"), Some("OFF".into()));
        assert_eq!(prop(&ha, "ice_plus"), Some("OFF".into()));
        assert_eq!(prop(&ha, "ice_maker"), Some("Full".into()));
        assert_eq!(prop(&ha, "sabbath_mode"), Some("OFF".into()));
        assert_eq!(prop(&ha, "smart_learner"), Some("ON".into()));
        assert_eq!(prop(&ha, "smart_grid"), Some("Seasonal Energy Saver".into()));
        assert_eq!(prop(&ha, "water_filter"), Some(PropertyValue::Int(0)));
        assert_eq!(prop(&ha, "button_sound"), Some("ON".into()));
        assert_eq!(prop(&ha, "notification_sound"), Some("Melody 1".into()));

        thinq.emit_data(&hex_decode(FRAME_FRIDGE_41));
        assert_eq!(prop(&ha, "fridge_setpoint"), Some(PropertyValue::Int(41)));
        thinq.emit_data(&hex_decode(FRAME_FREEZER_0));
        assert_eq!(prop(&ha, "freezer_setpoint"), Some(PropertyValue::Int(0)));
        thinq.emit_data(&hex_decode(FRAME_DOOR_OPEN));
        assert_eq!(prop(&ha, "door"), Some("ON".into()));
        thinq.emit_data(&hex_decode(FRAME_ICE_PLUS_ON));
        assert_eq!(prop(&ha, "ice_plus"), Some("ON".into()));
        thinq.emit_data(&hex_decode(FRAME_ICE_MAKER_MAKING));
        assert_eq!(prop(&ha, "ice_maker"), Some("Ice Making".into()));
        thinq.emit_data(&hex_decode(FRAME_SABBATH_ON));
        assert_eq!(prop(&ha, "sabbath_mode"), Some("ON".into()));

        thinq.emit_data(&hex_decode(FRAME_USAGE));
        assert_eq!(prop(&ha, "door_openings"), Some(PropertyValue::Int(35)));
        assert_eq!(prop(&ha, "door_open_time"), Some(PropertyValue::Int(458)));

        thinq.emit_data(&rethink_core::wrap_aabb(&hex_decode("103E0012012C05")));
        assert_eq!(prop(&ha, "energy"), Some(PropertyValue::Int(300)));
    }

    #[test]
    fn writes_match_captured_f017_frames_and_celsius_tables() {
        let (_, thinq, dev) = make();
        thinq.emit_data(&hex_decode(FRAME_INITIAL_10EB));

        let sent = |p: &str, v: &str| {
            thinq.reset_recorder();
            dev.set_property(p, v);
            hex_encode(&thinq.outbox()[0])
        };

        assert_eq!(sent("fridge_setpoint", "41"), APP_FRIDGE_41);
        assert_eq!(sent("freezer_setpoint", "0"), APP_FREEZER_0);
        assert_eq!(sent("ice_plus", "ON"), APP_ICE_PLUS_ON);
        assert_eq!(sent("ice_plus", "OFF"), APP_ICE_PLUS_OFF);

        // Switch to Celsius and verify non-linear tables + invalid rejection
        thinq.emit_data(&hex_decode(FRAME_UNIT_C));
        thinq.reset_recorder();
        dev.set_property("fridge_setpoint", "4");
        assert_eq!(thinq.outbox()[0][4 + 1], 5);
        assert_eq!(thinq.outbox()[0][4 + 8], 1);

        thinq.reset_recorder();
        dev.set_property("freezer_setpoint", "-18");
        assert_eq!(thinq.outbox()[0][4 + 2], 7);
        assert_eq!(thinq.outbox()[0][4 + 8], 1);

        thinq.reset_recorder();
        dev.set_property("fridge_setpoint", "32");
        dev.set_property("freezer_setpoint", "-99");
        dev.set_property("smart_grid", "Invalid");
        dev.set_property("notification_sound", "Invalid");
        assert!(thinq.outbox().is_empty());
    }
}
