//! F_V7_F___W.B_2QEUK — LG CV50V6S2EE washer/dryer combo (EU).
//!
//! 32-byte class `0x20` status (`20EB`/`20EC`), `auto_ack` enabled. Shares the
//! `washer_common` tables (courses, temperature, spin, soil, rinse, drying) plus
//! child/door lock, energy, and power/start/pause buttons. Port of upstream PR #374.

use crate::device_trait::DeviceHandler;
use crate::devices::washer_ctrl::{request_status, set_power_start_pause};
use crate::washer_common::{
    course_name, drying_mode, rinse_name, soil_level, spin_value, temperature_value,
    COURSE_OPTIONS, RINSE_LABELS, SOIL_LABELS, SPIN_LABELS, TEMPERATURE_LABELS,
};
use rethink_core::device_base::{default_config, process_common_status, AabbDeviceCore};
use rethink_core::{HaConnection, Metadata, PropertyValue, Thinq2Device};
use serde_json::json;
use std::sync::Arc;

const STATUS_LENGTH: usize = 32;
const FLAGS_BYTE: usize = 17;
const FLAG_CHILD_LOCK: u8 = 0x80;
const FLAG_DOOR_LOCKED: u8 = 0x40;

const STATUS_OPTIONS: &[&str] = &[
    "Off",
    "Standby",
    "Paused",
    "Delayed",
    "Detecting",
    "Washing",
    "Rinsing",
    "Spinning",
    "Drying",
    "End",
    "Cool down",
    "Rinse hold",
    "Refreshing",
    "Demo",
    "Error",
];

fn status_name(code: u8) -> Option<&'static str> {
    Some(match code {
        0 => "Off",
        1 => "Standby",
        2 => "Paused",
        3 => "Delayed",
        4 => "Detecting",
        6 => "Washing",
        7 => "Rinsing",
        8 => "Spinning",
        9 => "Drying",
        10 => "End",
        11 => "Cool down",
        12 => "Rinse hold",
        14 | 15 => "Refreshing",
        16 => "Demo",
        18 => "Error",
        _ => return None,
    })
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
        let course_opts: Vec<&str> = COURSE_OPTIONS.iter().map(|(_, n)| *n).collect();
        let dry_opts = [
            "Not selected",
            "Normal",
            "Turbo",
            "Eco",
            "Low temperature",
            "Cupboard",
            "Iron",
            "30 min",
            "60 min",
            "90 min",
            "120 min",
            "150 min",
        ];
        let mut cfg = default_config(&meta, Some(json!({"name": "LG Washer"})));
        cfg.components = [
            (
                "power".into(),
                json!({
                    "platform": "switch",
                    "unique_id": "$deviceid-power",
                    "state_topic": "$this/power",
                    "command_topic": "$this/power/set",
                    "name": "",
                    "icon": "mdi:washing-machine",
                }),
            ),
            (
                "start".into(),
                json!({
                    "platform": "button",
                    "unique_id": "$deviceid-start",
                    "command_topic": "$this/start/set",
                    "payload_press": "",
                    "name": "Start",
                    "icon": "mdi:play-circle-outline",
                }),
            ),
            (
                "pause".into(),
                json!({
                    "platform": "button",
                    "unique_id": "$deviceid-pause",
                    "command_topic": "$this/pause/set",
                    "payload_press": "",
                    "name": "Pause",
                    "icon": "mdi:pause-circle-outline",
                }),
            ),
            (
                "status".into(),
                json!({
                    "platform": "sensor",
                    "unique_id": "$deviceid-status",
                    "state_topic": "$this/status",
                    "name": "Status",
                    "icon": "mdi:state-machine",
                    "device_class": "enum",
                    "options": STATUS_OPTIONS,
                }),
            ),
            (
                "course".into(),
                json!({
                    "platform": "sensor",
                    "unique_id": "$deviceid-course",
                    "state_topic": "$this/course",
                    "name": "Course",
                    "icon": "mdi:pin-outline",
                    "device_class": "enum",
                    "options": course_opts,
                }),
            ),
            (
                "temp".into(),
                json!({
                    "platform": "sensor",
                    "unique_id": "$deviceid-temp",
                    "state_topic": "$this/temp",
                    "name": "Temperature",
                    "device_class": "enum",
                    "options": TEMPERATURE_LABELS,
                }),
            ),
            (
                "spin".into(),
                json!({
                    "platform": "sensor",
                    "unique_id": "$deviceid-spin",
                    "state_topic": "$this/spin",
                    "name": "Spin",
                    "icon": "mdi:autorenew",
                    "device_class": "enum",
                    "options": SPIN_LABELS,
                }),
            ),
            (
                "soil".into(),
                json!({
                    "platform": "sensor",
                    "unique_id": "$deviceid-soil",
                    "state_topic": "$this/soil",
                    "name": "Soil level",
                    "icon": "mdi:tshirt-crew",
                    "device_class": "enum",
                    "options": SOIL_LABELS,
                }),
            ),
            (
                "dry".into(),
                json!({
                    "platform": "sensor",
                    "unique_id": "$deviceid-dry",
                    "state_topic": "$this/dry",
                    "name": "Drying",
                    "icon": "mdi:tumble-dryer",
                    "device_class": "enum",
                    "options": dry_opts,
                }),
            ),
            (
                "rinse".into(),
                json!({
                    "platform": "sensor",
                    "unique_id": "$deviceid-rinse",
                    "state_topic": "$this/rinse",
                    "name": "Rinse",
                    "icon": "mdi:water-plus",
                    "device_class": "enum",
                    "options": RINSE_LABELS,
                }),
            ),
            (
                "initial_time".into(),
                json!({
                    "platform": "sensor",
                    "unique_id": "$deviceid-initial_time",
                    "state_topic": "$this/initial_time",
                    "device_class": "duration",
                    "unit_of_measurement": "min",
                    "name": "Initial time",
                }),
            ),
            (
                "remaining_time".into(),
                json!({
                    "platform": "sensor",
                    "unique_id": "$deviceid-remaining_time",
                    "state_topic": "$this/remaining_time",
                    "device_class": "duration",
                    "unit_of_measurement": "min",
                    "name": "Remaining time",
                }),
            ),
            (
                "door_lock".into(),
                json!({
                    "platform": "binary_sensor",
                    "unique_id": "$deviceid-door_lock",
                    "state_topic": "$this/door_lock",
                    "name": "Door lock",
                    "device_class": "lock",
                }),
            ),
            (
                "energy".into(),
                json!({
                    "platform": "sensor",
                    "unique_id": "$deviceid-energy",
                    "state_topic": "$this/energy",
                    "name": "Energy",
                    "icon": "mdi:lightning-bolt",
                    "device_class": "energy",
                    "state_class": "total_increasing",
                    "unit_of_measurement": "Wh",
                }),
            ),
            (
                "child_lock".into(),
                json!({
                    "platform": "binary_sensor",
                    "unique_id": "$deviceid-child_lock",
                    "state_topic": "$this/child_lock",
                    "name": "Child lock",
                    "device_class": "lock",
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
                if let Some(s) = process_common_status(inner, 0x20, STATUS_LENGTH) {
                    dev.process_status(s);
                }
            }
        }));
        this
    }

    fn process_status(&self, s: &[u8]) {
        let status = s[2];
        let on = status != 0;

        self.core.publish_on_off("power", on);
        self.core
            .publish_property("status", status_name(status).unwrap_or("None").into());
        self.core.publish_property(
            "course",
            if on {
                course_name(u32::from(s[7])).unwrap_or("None")
            } else {
                "None"
            }
            .into(),
        );
        self.core.publish_property(
            "spin",
            if on {
                spin_value(usize::from(s[10])).unwrap_or("None")
            } else {
                "None"
            }
            .into(),
        );
        self.core.publish_property(
            "temp",
            if on {
                temperature_value(usize::from(s[11])).unwrap_or("None")
            } else {
                "None"
            }
            .into(),
        );
        self.core.publish_property(
            "soil",
            if on {
                soil_level(usize::from(s[9])).unwrap_or("None")
            } else {
                "None"
            }
            .into(),
        );
        self.core.publish_property(
            "rinse",
            if on {
                rinse_name(usize::from(s[12])).unwrap_or("None")
            } else {
                "None"
            }
            .into(),
        );
        self.core.publish_property(
            "dry",
            if on {
                drying_mode(u32::from(s[13])).unwrap_or("None")
            } else {
                "None"
            }
            .into(),
        );
        self.core.publish_property(
            "remaining_time",
            if on {
                PropertyValue::Int(i64::from(s[3]) * 60 + i64::from(s[4]))
            } else {
                "None".into()
            },
        );
        self.core.publish_property(
            "initial_time",
            if on {
                PropertyValue::Int(i64::from(s[5]) * 60 + i64::from(s[6]))
            } else {
                "None".into()
            },
        );
        // device_class: lock is inverted: OFF = locked
        self.core
            .publish_on_off("child_lock", s[FLAGS_BYTE] & FLAG_CHILD_LOCK == 0);
        self.core
            .publish_on_off("door_lock", s[FLAGS_BYTE] & FLAG_DOOR_LOCKED == 0);
        let energy = u16::from_be_bytes([s[30], s[31]]);
        self.core
            .publish_property("energy", PropertyValue::Int(i64::from(energy)));
    }
}

impl DeviceHandler for Device {
    fn id(&self) -> &str {
        &self.core.id
    }
    fn start(&self) {
        request_status(&self.core);
    }
    fn drop_device(&self) {
        self.core.drop_device();
    }
    fn set_property(&self, prop: &str, value: &str) {
        set_power_start_pause(&self.core, prop, value);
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
    const MODEL_ID: &str = "F_V7_F___W.B_2QEUK";

    const STANDBY_EB: &str = "AA2620EB001F0100000000000000000000000000000000000000002C00430000000000003FBB";
    const COTTON_EC: &str = "AA4620EC001F0100000000000000000000000000000000000000002C0043000000000000001F01040004000100030A0401000000000001000300002C004300000400000068BB";
    const TURBO59_EC: &str = "AA4620EC001F01031E031E0400030A0401000000000000000300002C0043000002000000001F01003B003B320003090401000000010000000100002C004300000100000066BB";
    const DOOR_LOCKED_EC: &str = "AA4620EC001F06003B003B320003090401000000010220000101002C0043000001000000001F06003B003B320003090401000000014220000101002C004300000100000077BB";
    const END_EC: &str = "AA4620EC001F080001003B320000090000000000004200000107002C00430000010001B3001F0A0000003B320000000000000000004000000108002C00430000010001B35EBB";
    const OFF_AFTER_WASH_EC: &str = "AA4620EC001F0A0000003B320000000000000000000000000108002C00430000010001B3001F000000003B32000000000000000000000000010A002C00430000010001B32FBB";

    fn make() -> (Arc<MockHaConnection>, Arc<MockThinq2Device>, Arc<dyn DeviceHandler>) {
        let ha = MockHaConnection::new();
        let meta = Metadata::new(MODEL_ID, MODEL_ID, "2.10.123");
        let thinq = MockThinq2Device::new(DEVICE_ID, meta.clone());
        let dev = create(ha.clone(), thinq.clone(), meta);
        (ha, thinq, dev)
    }

    fn prop(ha: &MockHaConnection, k: &str) -> Option<PropertyValue> {
        ha.device(DEVICE_ID)?.properties.get(k).cloned()
    }

    #[test]
    fn captured_cycle_and_controls() {
        let (ha, thinq, dev) = make();
        thinq.emit_data(&hex_decode(STANDBY_EB));
        assert_eq!(prop(&ha, "power"), Some("ON".into()));
        assert_eq!(prop(&ha, "status"), Some("Standby".into()));

        thinq.emit_data(&hex_decode(COTTON_EC));
        assert_eq!(prop(&ha, "course"), Some("Cotton".into()));
        assert_eq!(prop(&ha, "temp"), Some("40 °C".into()));
        assert_eq!(prop(&ha, "spin"), Some("1400 rpm".into()));
        assert_eq!(prop(&ha, "soil"), Some("Normal".into()));
        assert_eq!(prop(&ha, "remaining_time"), Some(PropertyValue::Int(240)));

        thinq.emit_data(&hex_decode(TURBO59_EC));
        assert_eq!(prop(&ha, "course"), Some("TurboWash 59".into()));
        assert_eq!(prop(&ha, "remaining_time"), Some(PropertyValue::Int(59)));

        thinq.emit_data(&hex_decode(DOOR_LOCKED_EC));
        assert_eq!(prop(&ha, "status"), Some("Washing".into()));
        assert_eq!(prop(&ha, "door_lock"), Some("OFF".into()));

        thinq.emit_data(&hex_decode(END_EC));
        assert_eq!(prop(&ha, "status"), Some("End".into()));
        assert_eq!(prop(&ha, "energy"), Some(PropertyValue::Int(435)));

        thinq.emit_data(&hex_decode(OFF_AFTER_WASH_EC));
        assert_eq!(prop(&ha, "power"), Some("OFF".into()));
        assert_eq!(prop(&ha, "course"), Some("None".into()));
        assert_eq!(prop(&ha, "remaining_time"), Some("None".into()));
        assert_eq!(prop(&ha, "energy"), Some(PropertyValue::Int(435)));

        thinq.reset_recorder();
        dev.set_property("power", "ON");
        dev.set_property("power", "OFF");
        dev.set_property("start", "");
        dev.set_property("pause", "");
        let cmds: Vec<String> = thinq.outbox().iter().map(|b| hex_encode(b)).collect();
        assert_eq!(
            cmds,
            [
                "AA08F02A010098BB",
                "AA09F0240101009CBB",
                "AA09F02405010098BB",
                "AA09F02404010099BB",
            ]
        );
    }
}
