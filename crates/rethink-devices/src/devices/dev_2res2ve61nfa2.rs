//! 2RES2VE61NFA2 — LG GS-L6104EV side-by-side refrigerator.
//!
//! 95-byte class `0x10` status (`10EB`/`10EC`) in the common fridge layout,
//! 118-byte `F0 17` fridge/freezer setpoint writes, 15-minute `10AF` energy
//! deltas summed into a running Wh total, and `10C5` door usage totals.
//! `auto_ack` is on so the appliance stops repeating its `10 0A` sync envelope.
//! Port of upstream PR #382.

use crate::device_trait::DeviceHandler;
use crate::devices::washer_ctrl::request_fridge_status;
use crate::fridge_common::{
    convert_freezer_temperature, convert_fridge_temperature, freezer_range, fridge_range,
    status_get, unpack_status, TemperatureUnit,
};
use rethink_core::device_base::{default_config, process_common_status, AabbDeviceCore};
use rethink_core::{HaConnection, Metadata, PropertyValue, Thinq2Device};
use rethink_util::sync::Mutex;
use serde_json::json;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

const STATUS_LENGTH: usize = 95;
const DOOR_OPENINGS_RECORD: u8 = 0x01;
const DOOR_OPEN_TIME_RECORD: u8 = 0x11;
const COMMAND_LENGTH: usize = 118;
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

pub struct Device {
    core: Arc<AabbDeviceCore>,
    meta: Metadata,
    unit: Mutex<Option<TemperatureUnit>>,
    energy_wh: AtomicU64,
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
            energy_wh: AtomicU64::new(0),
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
        let (uom, fridge_min, fridge_max) = fridge_range(unit);
        let (_, freezer_min, freezer_max) = freezer_range(unit);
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
                "energy".into(),
                json!({
                    "platform": "sensor",
                    "device_class": "energy",
                    "unique_id": "$deviceid-energy",
                    "state_topic": "$this/energy",
                    "unit_of_measurement": "Wh",
                    "state_class": "total_increasing",
                    "name": "Energy",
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
        if buf.len() >= 5 && buf[0] == 0x10 && buf[1] == 0xaf {
            let delta = u64::from(u16::from_be_bytes([buf[3], buf[4]]));
            let total = self.energy_wh.fetch_add(delta, Ordering::Relaxed) + delta;
            if self.unit.lock().is_some() {
                self.core
                    .publish_property("energy", PropertyValue::Int(total as i64));
            }
            return;
        }
        if buf.len() >= 4 && buf[0] == 0x10 && buf[1] == 0xc5 {
            self.process_usage(&buf[2..]);
        }
    }

    fn process_status(&self, cur: &[u8]) {
        let s = unpack_status(cur);
        let unit = if status_get(&s, "tempUnit") != 0 {
            TemperatureUnit::C
        } else {
            TemperatureUnit::F
        };
        self.set_temperature_unit(unit);
        self.core
            .publish_on_off("door", status_get(&s, "anyDoorOpen") == 1);
        self.core.publish_property(
            "fridge_setpoint",
            PropertyValue::Int(i64::from(convert_fridge_temperature(
                unit,
                i32::from(status_get(&s, "fridgeSetpoint")),
            ))),
        );
        self.core.publish_property(
            "freezer_setpoint",
            PropertyValue::Int(i64::from(convert_freezer_temperature(
                unit,
                i32::from(status_get(&s, "freezerSetpoint")),
            ))),
        );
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
    fn command(&self, fields: &[(usize, u8)]) {
        let mut msg = vec![0xffu8; 2 + COMMAND_LENGTH];
        msg[0] = 0xf0;
        msg[1] = 0x17;
        for &(index, value) in COMMAND_FIXED {
            msg[2 + index] = value;
        }
        for &(index, value) in fields {
            msg[2 + index] = value;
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
        let unit = self.unit.lock().unwrap_or(TemperatureUnit::C);
        let unit_byte = u8::from(unit == TemperatureUnit::C);
        let Ok(temp) = value.parse::<i32>() else {
            return;
        };
        match prop {
            "fridge_setpoint" => {
                let (_, min, max) = fridge_range(unit);
                if (min..=max).contains(&temp) {
                    let raw = convert_fridge_temperature(unit, temp) as u8;
                    self.command(&[(1, raw), (8, unit_byte)]);
                }
            }
            "freezer_setpoint" => {
                let (_, min, max) = freezer_range(unit);
                if (min..=max).contains(&temp) {
                    let raw = convert_freezer_temperature(unit, temp) as u8;
                    self.command(&[(2, raw), (8, unit_byte)]);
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
    const MODEL_ID: &str = "2RES2VE61NFA2";

    const SAMPLE_INITIAL: &str = "AA6510EB0205050102000000010001FFFFFF00010000FFFFFFFFFF00FF02000000FF000000FF00FFFFFFFFFF01FF00FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF0078FF0000FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF0000FFFFFFFF000100FF0008BB";
    const SAMPLE_DOOR_OPEN: &str = "AAC410EC0205050102000000010001FFFFFF00010000FFFFFFFFFF00FF02000000FF000000FF00FFFFFFFFFF01FF00FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF0078FF0000FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF0000FFFFFFFF000100FF000205050102000001010001FFFFFF00010000FFFFFFFFFF00FF02000000FF000000FF00FFFFFFFFFF01FF00FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF0078FF0000FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF0000FFFFFFFF000100FF0044BB";
    const SAMPLE_ENERGY: &str = "AA0910AF0F000ADEBB";
    const SAMPLE_USAGE: &str = "AA2C10C5020601000300000402000000000003000300000311004400007E1200000000001300260000265FBB";
    const SENT_FRIDGE_4C: &str = "AA7CF017FF04FFFFFFFFFFFF01FFFFFFFFFFFFFFFFFFFFFFFF000000FFFF00FFFFFFFF00FFFFFFFFFFFFFFFFFF00FFFFFF1EFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF0AFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF00FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFBABB";
    const SENT_FRIDGE_3C: &str = "AA7CF017FF05FFFFFFFFFFFF01FFFFFFFFFFFFFFFFFFFFFFFF000000FFFF00FFFFFFFF00FFFFFFFFFFFFFFFFFF00FFFFFF1EFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF0AFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF00FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFA5BB";
    const SENT_FREEZER_M18C: &str = "AA7CF017FFFF04FFFFFFFFFF01FFFFFFFFFFFFFFFFFFFFFFFF000000FFFF00FFFFFFFF00FFFFFFFFFFFFFFFFFF00FFFFFF1EFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF0AFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF00FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFBABB";
    const SENT_FREEZER_M19C: &str = "AA7CF017FFFF05FFFFFFFFFF01FFFFFFFFFFFFFFFFFFFFFFFF000000FFFF00FFFFFFFF00FFFFFFFFFFFFFFFFFF00FFFFFF1EFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF0AFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF00FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFA5BB";

    fn make() -> (Arc<MockHaConnection>, Arc<MockThinq2Device>, Arc<dyn DeviceHandler>) {
        let ha = MockHaConnection::new();
        let meta = Metadata::new(MODEL_ID, MODEL_ID, "1.0");
        let thinq = MockThinq2Device::new(DEVICE_ID, meta.clone());
        let dev = create(ha.clone(), thinq.clone(), meta);
        (ha, thinq, dev)
    }

    fn prop(ha: &MockHaConnection, k: &str) -> Option<PropertyValue> {
        ha.device(DEVICE_ID)?.properties.get(k).cloned()
    }

    #[test]
    fn initial_status_door_energy_and_usage_decode() {
        let (ha, thinq, _dev) = make();
        assert!(ha.device(DEVICE_ID).is_none());

        thinq.emit_data(&hex_decode(SAMPLE_INITIAL));
        let comps = ha.device(DEVICE_ID).unwrap().config.unwrap().components;
        assert_eq!(comps["fridge_setpoint"]["platform"], json!("number"));
        assert_eq!(comps["fridge_setpoint"]["unit_of_measurement"], json!("°C"));
        assert_eq!(comps["fridge_setpoint"]["min"], json!(1));
        assert_eq!(comps["fridge_setpoint"]["max"], json!(7));
        assert_eq!(comps["freezer_setpoint"]["platform"], json!("number"));
        assert_eq!(comps["freezer_setpoint"]["min"], json!(-23));
        assert_eq!(comps["freezer_setpoint"]["max"], json!(-15));
        assert_eq!(prop(&ha, "fridge_setpoint"), Some(PropertyValue::Int(3)));
        assert_eq!(prop(&ha, "freezer_setpoint"), Some(PropertyValue::Int(-19)));
        assert_eq!(prop(&ha, "door"), Some("OFF".into()));

        thinq.emit_data(&hex_decode(SAMPLE_DOOR_OPEN));
        assert_eq!(prop(&ha, "door"), Some("ON".into()));

        thinq.emit_data(&hex_decode(SAMPLE_ENERGY));
        thinq.emit_data(&hex_decode(SAMPLE_ENERGY));
        assert_eq!(prop(&ha, "energy"), Some(PropertyValue::Int(20)));

        thinq.emit_data(&hex_decode(SAMPLE_USAGE));
        assert_eq!(prop(&ha, "door_openings"), Some(PropertyValue::Int(4)));
        assert_eq!(prop(&ha, "door_open_time"), Some(PropertyValue::Int(126)));
    }

    #[test]
    fn setpoint_writes_send_verified_f017_commands() {
        for (key, value, expected) in [
            ("fridge_setpoint", "4", SENT_FRIDGE_4C),
            ("fridge_setpoint", "3", SENT_FRIDGE_3C),
            ("freezer_setpoint", "-18", SENT_FREEZER_M18C),
            ("freezer_setpoint", "-19", SENT_FREEZER_M19C),
        ] {
            let (_ha, thinq, dev) = make();
            thinq.emit_data(&hex_decode(SAMPLE_INITIAL));
            thinq.reset_recorder();
            dev.set_property(key, value);
            assert_eq!(thinq.outbox().len(), 1, "{key}={value}");
            assert_eq!(hex_encode(&thinq.outbox()[0]), expected, "{key}={value}");
        }
    }

    #[test]
    fn out_of_range_or_unknown_writes_send_nothing() {
        for (key, value) in [
            ("fridge_setpoint", "0"),
            ("fridge_setpoint", "8"),
            ("fridge_setpoint", "3.5"),
            ("freezer_setpoint", "-24"),
            ("freezer_setpoint", "-14"),
            ("nonsense", "1"),
        ] {
            let (_ha, thinq, dev) = make();
            thinq.emit_data(&hex_decode(SAMPLE_INITIAL));
            thinq.reset_recorder();
            dev.set_property(key, value);
            assert!(thinq.outbox().is_empty(), "{key}={value}");
        }
    }
}
