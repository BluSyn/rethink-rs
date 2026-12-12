//! FATIU21019 — LG WM8980HVA front-load washer (read-only).
//!
//! Enveloped class `0x20` 48-byte status records (`0xEB`/`0xEC`, no `0x0A` marker),
//! sharing `f3p3cyk2_`'s value tables plus `Spin Only` (`0x4E`). `auto_ack` is enabled.
//! Port of upstream PR #391.

use super::f3p3cyk2_::{BUZZER, COURSES, ERRORS, RINSE, SOIL, SPIN, STATES, TEMP};
use crate::device_trait::DeviceHandler;
use rethink_core::device_base::{default_config, process_enveloped_status, AabbDeviceCore};
use rethink_core::{hex_decode, HaConnection, Metadata, PropertyValue, Thinq2Device};
use serde_json::json;
use std::sync::Arc;

const CLASS_BYTE: u8 = 0x20;
const RECORD_LEN: usize = 48;
const STATUS_REQUEST: &str = "F0ED112101000000180411120000";

const SOIL_OFFSET: usize = 1;
const TEMP_OFFSET: usize = 2;
const RINSE_OFFSET: usize = 3;
const SPIN_OFFSET: usize = 4;
const COURSE_OFFSET: usize = 5;
const RESERVE_TIME_OFFSET: usize = 11; // big-endian minutes
const REMAIN_TIME_OFFSET: usize = 14; // little-endian minutes
const INITIAL_TIME_OFFSET: usize = 16; // little-endian minutes
const SPENT_POWER_OFFSET: usize = 18;
const ERROR_OFFSET: usize = 19;
const STATE_OFFSET: usize = 21;
const LOAD_LEVEL_OFFSET: usize = 24;
const TUB_CLEAN_COUNT_OFFSET: usize = 28;
const BUZZER_OFFSET: usize = 29;
const OPT1_OFFSET: usize = 34;
const OPT1_COLD_WASH: u8 = 0x04;
const OPT1_TURBO_WASH: u8 = 0x20;
const OPT1_PRE_WASH: u8 = 0x40;
const OPT2_OFFSET: usize = 35;
const OPT2_STEAM: u8 = 0x10;
const OPT3_OFFSET: usize = 37;
const OPT3_REMOTE_START: u8 = 0x10;
const OPT3_CHILD_LOCK: u8 = 0x20;
const OPT3_DRUM_LIGHT: u8 = 0x40;
const OPT3_ADD_ITEM: u8 = 0x80;
const OPT4_OFFSET: usize = 39;
const OPT4_DELAY: u8 = 0x80;
const OPT6_OFFSET: usize = 40;
const OPT6_AI_DD: u8 = 0x01;

const STATE_OFF: u8 = 0;
const LOAD_LEVEL_UNSET: u8 = 0;

fn named(table: &[(u8, &'static str)], code: u8) -> Option<&'static str> {
    table.iter().find(|(c, _)| *c == code).map(|(_, n)| *n)
}

fn course_name(code: u8) -> Option<&'static str> {
    if code == 0x4e {
        Some("Spin Only")
    } else {
        named(COURSES, code)
    }
}

fn unique_labels(table: &[(u8, &'static str)]) -> Vec<&'static str> {
    let mut out = Vec::new();
    for (_, name) in table {
        if !out.contains(name) {
            out.push(*name);
        }
    }
    out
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
        let mut course_opts = unique_labels(COURSES);
        course_opts.push("Spin Only");
        let mut cfg = default_config(&meta, Some(json!({"name": "LG Washer"})));
        cfg.components = [
            ("power".into(), json!({"platform":"binary_sensor","unique_id":"$deviceid-power","state_topic":"$this/power","name":"Power","icon":"mdi:washing-machine","device_class":"running"})),
            ("status".into(), json!({"platform":"sensor","unique_id":"$deviceid-status","state_topic":"$this/status","name":"Status","icon":"mdi:state-machine","device_class":"enum","options":unique_labels(STATES)})),
            ("course".into(), json!({"platform":"sensor","unique_id":"$deviceid-course","state_topic":"$this/course","name":"Course","icon":"mdi:pin-outline","device_class":"enum","options":course_opts})),
            ("remaining_time".into(), json!({"platform":"sensor","unique_id":"$deviceid-remaining_time","state_topic":"$this/remaining_time","name":"Remaining time","icon":"mdi:timer-outline","device_class":"duration","unit_of_measurement":"min"})),
            ("initial_time".into(), json!({"platform":"sensor","unique_id":"$deviceid-initial_time","state_topic":"$this/initial_time","name":"Initial time","icon":"mdi:timer-sand","device_class":"duration","unit_of_measurement":"min"})),
            ("energy".into(), json!({"platform":"sensor","unique_id":"$deviceid-energy","state_topic":"$this/energy","name":"Cycle energy","icon":"mdi:lightning-bolt","device_class":"energy","state_class":"total_increasing","unit_of_measurement":"Wh"})),
            ("reserve_time".into(), json!({"platform":"sensor","unique_id":"$deviceid-reserve_time","state_topic":"$this/reserve_time","name":"Delay wash","icon":"mdi:timer-sand","device_class":"duration","unit_of_measurement":"min"})),
            ("delay_wash".into(), json!({"platform":"binary_sensor","unique_id":"$deviceid-delay_wash","state_topic":"$this/delay_wash","name":"Delay wash active","icon":"mdi:timer-sand"})),
            ("soil".into(), json!({"platform":"sensor","unique_id":"$deviceid-soil","state_topic":"$this/soil","name":"Soil level","icon":"mdi:liquid-spot","device_class":"enum","options":unique_labels(SOIL)})),
            ("spin".into(), json!({"platform":"sensor","unique_id":"$deviceid-spin","state_topic":"$this/spin","name":"Spin speed","icon":"mdi:rotate-3d-variant","device_class":"enum","options":unique_labels(SPIN)})),
            ("temp".into(), json!({"platform":"sensor","unique_id":"$deviceid-temp","state_topic":"$this/temp","name":"Temperature","icon":"mdi:thermometer","device_class":"enum","options":unique_labels(TEMP)})),
            ("rinse".into(), json!({"platform":"sensor","unique_id":"$deviceid-rinse","state_topic":"$this/rinse","name":"Rinse","icon":"mdi:water-plus","device_class":"enum","options":unique_labels(RINSE)})),
            ("load_level".into(), json!({"platform":"sensor","unique_id":"$deviceid-load_level","state_topic":"$this/load_level","name":"Load level","icon":"mdi:scale","entity_category":"diagnostic"})),
            ("tub_clean_count".into(), json!({"platform":"sensor","unique_id":"$deviceid-tub_clean_count","state_topic":"$this/tub_clean_count","name":"Washes since Tub Clean","icon":"mdi:counter","entity_category":"diagnostic"})),
            ("buzzer".into(), json!({"platform":"sensor","unique_id":"$deviceid-buzzer","state_topic":"$this/buzzer","name":"Signal","icon":"mdi:volume-high","device_class":"enum","options":unique_labels(BUZZER),"entity_category":"diagnostic"})),
            ("error_state".into(), json!({"platform":"binary_sensor","unique_id":"$deviceid-error_state","state_topic":"$this/error_state","name":"Error","device_class":"problem"})),
            ("error_message".into(), json!({"platform":"sensor","unique_id":"$deviceid-error_message","state_topic":"$this/error_message","name":"Error message","icon":"mdi:alert-circle-outline","entity_category":"diagnostic"})),
            ("turbo_wash".into(), json!({"platform":"binary_sensor","unique_id":"$deviceid-turbo_wash","state_topic":"$this/turbo_wash","name":"TurboWash","icon":"mdi:speedometer"})),
            ("pre_wash".into(), json!({"platform":"binary_sensor","unique_id":"$deviceid-pre_wash","state_topic":"$this/pre_wash","name":"Pre-wash","icon":"mdi:water-sync"})),
            ("cold_wash".into(), json!({"platform":"binary_sensor","unique_id":"$deviceid-cold_wash","state_topic":"$this/cold_wash","name":"Cold wash","icon":"mdi:snowflake"})),
            ("steam".into(), json!({"platform":"binary_sensor","unique_id":"$deviceid-steam","state_topic":"$this/steam","name":"Steam","icon":"mdi:kettle-steam"})),
            ("add_item".into(), json!({"platform":"binary_sensor","unique_id":"$deviceid-add_item","state_topic":"$this/add_item","name":"Add item","icon":"mdi:tshirt-crew-outline"})),
            ("remote_start".into(), json!({"platform":"binary_sensor","unique_id":"$deviceid-remote_start","state_topic":"$this/remote_start","name":"Remote start","icon":"mdi:cellphone-wireless","entity_category":"diagnostic"})),
            ("child_lock".into(), json!({"platform":"binary_sensor","unique_id":"$deviceid-child_lock","state_topic":"$this/child_lock","name":"Child lock","icon":"mdi:lock","entity_category":"diagnostic"})),
            ("drum_light".into(), json!({"platform":"binary_sensor","unique_id":"$deviceid-drum_light","state_topic":"$this/drum_light","name":"Drum light","icon":"mdi:lightbulb","entity_category":"diagnostic"})),
            ("ai".into(), json!({"platform":"binary_sensor","unique_id":"$deviceid-ai","state_topic":"$this/ai","name":"AI DD","icon":"mdi:brain","entity_category":"diagnostic"})),
        ]
        .into_iter()
        .collect();
        core.set_config(cfg);

        let this = Arc::new(Self { core });
        let dev = this.clone();
        thinq.on_data(Box::new(move |data| {
            if let Some(inner) = dev.core.process_data_envelope(data) {
                if let Some(rec) = process_enveloped_status(inner, CLASS_BYTE, RECORD_LEN) {
                    dev.process_status(rec);
                }
            }
        }));
        this
    }

    fn process_status(&self, rec: &[u8]) {
        let state = rec[STATE_OFFSET];
        let is_off = state == STATE_OFF;

        self.core.publish_on_off("power", !is_off);
        self.core
            .publish_property("status", named(STATES, state).unwrap_or("None").into());
        self.core.publish_property(
            "course",
            course_name(rec[COURSE_OFFSET]).unwrap_or("None").into(),
        );
        self.core
            .publish_property("soil", named(SOIL, rec[SOIL_OFFSET]).unwrap_or("None").into());
        self.core
            .publish_property("spin", named(SPIN, rec[SPIN_OFFSET]).unwrap_or("None").into());
        self.core
            .publish_property("temp", named(TEMP, rec[TEMP_OFFSET]).unwrap_or("None").into());
        self.core.publish_property(
            "rinse",
            named(RINSE, rec[RINSE_OFFSET]).unwrap_or("None").into(),
        );
        let rem = if is_off {
            0
        } else {
            i64::from(u16::from_le_bytes([
                rec[REMAIN_TIME_OFFSET],
                rec[REMAIN_TIME_OFFSET + 1],
            ]))
        };
        let ini = if is_off {
            0
        } else {
            i64::from(u16::from_le_bytes([
                rec[INITIAL_TIME_OFFSET],
                rec[INITIAL_TIME_OFFSET + 1],
            ]))
        };
        self.core
            .publish_property("remaining_time", PropertyValue::Int(rem));
        self.core
            .publish_property("initial_time", PropertyValue::Int(ini));
        self.core.publish_property(
            "energy",
            PropertyValue::Int(i64::from(rec[SPENT_POWER_OFFSET])),
        );
        let res = u16::from_be_bytes([rec[RESERVE_TIME_OFFSET], rec[RESERVE_TIME_OFFSET + 1]]);
        self.core
            .publish_property("reserve_time", PropertyValue::Int(i64::from(res)));
        self.core
            .publish_on_off("delay_wash", (rec[OPT4_OFFSET] & OPT4_DELAY) != 0);

        let err = rec[ERROR_OFFSET];
        self.core.publish_on_off("error_state", err != 0);
        let err_msg = if err == 0 {
            "-".to_string()
        } else if let Some(msg) = named(ERRORS, err) {
            msg.to_string()
        } else {
            format!("Unknown error (0x{err:02X})")
        };
        self.core.publish_property("error_message", err_msg.into());

        let load = rec[LOAD_LEVEL_OFFSET];
        self.core.publish_property(
            "load_level",
            if load == LOAD_LEVEL_UNSET {
                "None".into()
            } else {
                PropertyValue::Int(i64::from(load))
            },
        );
        self.core.publish_property(
            "tub_clean_count",
            PropertyValue::Int(i64::from(rec[TUB_CLEAN_COUNT_OFFSET])),
        );
        self.core.publish_property(
            "buzzer",
            named(BUZZER, rec[BUZZER_OFFSET]).unwrap_or("None").into(),
        );

        let opt1 = rec[OPT1_OFFSET];
        self.core
            .publish_on_off("turbo_wash", (opt1 & OPT1_TURBO_WASH) != 0);
        self.core
            .publish_on_off("pre_wash", (opt1 & OPT1_PRE_WASH) != 0);
        self.core
            .publish_on_off("cold_wash", (opt1 & OPT1_COLD_WASH) != 0);
        self.core
            .publish_on_off("steam", (rec[OPT2_OFFSET] & OPT2_STEAM) != 0);

        let opt3 = rec[OPT3_OFFSET];
        self.core
            .publish_on_off("add_item", (opt3 & OPT3_ADD_ITEM) != 0);
        self.core
            .publish_on_off("remote_start", (opt3 & OPT3_REMOTE_START) != 0);
        self.core
            .publish_on_off("child_lock", (opt3 & OPT3_CHILD_LOCK) != 0);
        self.core
            .publish_on_off("drum_light", (opt3 & OPT3_DRUM_LIGHT) != 0);
        self.core
            .publish_on_off("ai", (rec[OPT6_OFFSET] & OPT6_AI_DD) != 0);
    }
}

impl DeviceHandler for Device {
    fn id(&self) -> &str {
        &self.core.id
    }
    fn start(&self) {
        self.core.send(&hex_decode(STATUS_REQUEST));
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
    use rethink_core::{hex_decode, MockHaConnection, MockThinq2Device};

    const DEVICE_ID: &str = "test-id";
    const MODEL_ID: &str = "FATIU21019";

    const SPEED_WASH: &str = "aaff200a00720065a6000100ec00600003100e0e4f00000000000000003d003d000000000100690700000222000000000000000040000000000000000000000001120e104a00000000000000000f000f00000000010069070000012200000000000000004000000000000000000000d38bbb";
    const SPIN_ONLY: &str = "aaff200a0072006648000100ec00600003100e102e0000000000000000410041000000000100690000000122000000000020000000000001000000000000000000000e0f4e00000000000000000b000b00000000010069070000002200000000000000000000000000000000000000398abb";
    const SIGNAL_ON: &str = "aaff200a00720065d9000100ec00600003100e0f2e0000000000000000300030000000000100690000000122000000000020000000000001000000000000000003100e0f2e000000000000000030003000000000010069000000012204000000002000000000000100000000000000c73cbb";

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
    fn decodes_speed_wash_spin_only_signal_and_is_read_only() {
        let (ha, thinq, dev) = make();
        thinq.emit_data(&hex_decode(SPEED_WASH));
        assert_eq!(prop(&ha, "power"), Some("ON".into()));
        assert_eq!(prop(&ha, "status"), Some("Standby".into()));
        assert_eq!(prop(&ha, "course"), Some("Speed Wash".into()));
        assert_eq!(prop(&ha, "soil"), Some("Light".into()));
        assert_eq!(prop(&ha, "temp"), Some("Hot".into()));
        assert_eq!(prop(&ha, "spin"), Some("Extra High".into()));
        assert_eq!(prop(&ha, "remaining_time"), Some(PropertyValue::Int(15)));
        assert_eq!(prop(&ha, "drum_light"), Some("ON".into()));
        assert_eq!(prop(&ha, "error_state"), Some("OFF".into()));
        assert_eq!(prop(&ha, "error_message"), Some("-".into()));

        thinq.emit_data(&hex_decode(SPIN_ONLY));
        assert_eq!(prop(&ha, "course"), Some("Spin Only".into()));
        assert_eq!(prop(&ha, "temp"), Some("None".into()));
        assert_eq!(prop(&ha, "soil"), Some("None".into()));
        assert_eq!(prop(&ha, "remaining_time"), Some(PropertyValue::Int(11)));

        thinq.emit_data(&hex_decode(SIGNAL_ON));
        assert_eq!(prop(&ha, "course"), Some("Normal".into()));
        assert_eq!(prop(&ha, "buzzer"), Some("4".into()));
        assert_eq!(prop(&ha, "turbo_wash"), Some("ON".into()));
        assert_eq!(prop(&ha, "ai"), Some("ON".into()));

        thinq.reset_recorder();
        dev.set_property("power", "OFF");
        assert!(thinq.outbox().is_empty());
    }
}
