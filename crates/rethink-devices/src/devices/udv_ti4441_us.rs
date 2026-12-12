//! UDV_TI4441_US — LG DLEX8980V electric dryer (read-only).
//!
//! Shares `RV13D4ASJW_D_US`'s 29-byte class `0x30` status block (`0x1b` marker),
//! dial codes, dry level, temperature, Time Dry, More/Less Time, Signal, Steam,
//! AI, and options, kept strictly read-only with error entities withheld
//! (`rec[7]` reads `0x09` during normal Steam Fresh cycles). Port of upstream PR #389.

use crate::device_trait::DeviceHandler;
use rethink_core::device_base::{default_config, process_common_status, AabbDeviceCore};
use rethink_core::{HaConnection, Metadata, PropertyValue, Thinq2Device};
use serde_json::json;
use std::sync::Arc;

const CLASS_BYTE: u8 = 0x30;
const STATUS_LENGTH: usize = 29;
const RECORD_MARKER: u8 = 0x1b;
const STATUS_REQUEST: &[u8] = &[0xf0, 0xed, 0x11, 0x21, 0x01, 0x00, 0x00, 0x00, 0x18, 0x00];

const PHASE_OFFSET: usize = 1;
const TIME_HOUR_OFFSET: usize = 2;
const TIME_MIN_OFFSET: usize = 3;
const INITIAL_TIME_HOUR_OFFSET: usize = 4;
const INITIAL_TIME_MIN_OFFSET: usize = 5;
const COURSE_OFFSET: usize = 6;
const DRY_LEVEL_OFFSET: usize = 8;
const TEMP_OFFSET: usize = 9;
const TIME_DRY_OFFSET: usize = 10;
const SIGNAL_OFFSET: usize = 11;
const MORE_LESS_TIME_OFFSET: usize = 12;
const FLAGS_OFFSET: usize = 15;
const OPT2_OFFSET: usize = 16;
const OPT3_OFFSET: usize = 17;
const LOAD_ITEM_OFFSET: usize = 23;

const PHASE_OFF: u8 = 0x00;
const COURSE_TIME_DRY: u8 = 0x12;
const COURSE_STEAM_FRESH: u8 = 0x15;
const COURSE_STEAM_SANITARY: u8 = 0x16;

const FLAG_CHILD_LOCK: u8 = 0x01;
const FLAG_REDUCE_STATIC: u8 = 0x02;
const FLAG_DAMP_DRY_SIGNAL: u8 = 0x08;
const FLAG_WRINKLE_CARE: u8 = 0x10;
const FLAG_DRUM_LIGHT: u8 = 0x40;

const OPT2_REMOTE_START: u8 = 0x01;
const OPT2_ENERGY_SAVER: u8 = 0x02;
const OPT2_TURBO_STEAM: u8 = 0x04;
const OPT2_ENERGY_SAVER_AUTO: u8 = 0x80;
const OPT3_AI: u8 = 0x04;

const STATUS: &[(u8, &str)] = &[
    (0x00, "Off"),
    (0x01, "Standby"),
    (0x03, "Paused"),
    (0x32, "Drying"),
    (0x33, "Cooling"),
    (0x04, "End"),
    (0x38, "Wrinkle care"),
];

const COURSE: &[(u8, &str)] = &[
    (0x01, "Heavy Duty"),
    (0x02, "Towels"),
    (0x03, "Normal"),
    (0x04, "Perm. Press"),
    (0x05, "Delicates"),
    (0x06, "Ultra Delicate"),
    (0x07, "Bedding"),
    (0x08, "Antibacterial"),
    (0x09, "Small Load"),
    (0x0a, "Khaki/Jean"),
    (0x0b, "Sportswear"),
    (0x0c, "Kidswear"),
    (0x0d, "Low Temp Dry"),
    (0x0e, "Jumbo Dry"),
    (0x10, "Speed Dry"),
    (0x11, "Air Dry"),
    (0x12, "Time Dry"),
    (0x13, "Rack Dry"),
    (0x15, "Steam Fresh"),
    (0x16, "Steam Sanitary"),
    (0x1a, "Super Dry"),
];

const DRY_LEVEL: &[(u8, &str)] = &[
    (0, "Not selected"),
    (1, "Damp"),
    (2, "Less"),
    (3, "Normal"),
    (4, "More"),
    (5, "Very"),
];

const TEMP: &[(u8, &str)] = &[
    (0, "Not selected"),
    (1, "Ultra Low"),
    (2, "Low"),
    (3, "Medium"),
    (4, "Mid High"),
    (5, "High"),
];

const SIGNAL: &[(u8, &str)] = &[(0, "Off"), (4, "On")];

fn named(table: &[(u8, &'static str)], code: u8) -> Option<&'static str> {
    table.iter().find(|(c, _)| *c == code).map(|(_, n)| *n)
}

fn labels(table: &[(u8, &'static str)]) -> Vec<&'static str> {
    table.iter().map(|(_, n)| *n).collect()
}

fn time_dry_minutes(rec: &[u8]) -> i64 {
    if rec[COURSE_OFFSET] != COURSE_TIME_DRY {
        return 0;
    }
    match rec[TIME_DRY_OFFSET] {
        1 => 20,
        2 => 30,
        3 => 40,
        4 => 50,
        5 => 60,
        _ => 0,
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
        let mut cfg = default_config(&meta, Some(json!({"name": "LG Dryer"})));
        cfg.components = [
            ("power".into(), json!({"platform":"binary_sensor","unique_id":"$deviceid-power","state_topic":"$this/power","name":"Power","icon":"mdi:tumble-dryer","device_class":"running"})),
            ("status".into(), json!({"platform":"sensor","unique_id":"$deviceid-status","state_topic":"$this/status","name":"Status","icon":"mdi:state-machine","device_class":"enum","options":labels(STATUS)})),
            ("course".into(), json!({"platform":"sensor","unique_id":"$deviceid-course","state_topic":"$this/course","name":"Course","icon":"mdi:pin-outline","device_class":"enum","options":labels(COURSE)})),
            ("remaining_time".into(), json!({"platform":"sensor","unique_id":"$deviceid-remaining_time","state_topic":"$this/remaining_time","name":"Remaining time","icon":"mdi:timer-outline","device_class":"duration","unit_of_measurement":"min"})),
            ("initial_time".into(), json!({"platform":"sensor","unique_id":"$deviceid-initial_time","state_topic":"$this/initial_time","name":"Initial time","icon":"mdi:timer-sand","device_class":"duration","unit_of_measurement":"min"})),
            ("dry_level".into(), json!({"platform":"sensor","unique_id":"$deviceid-dry_level","state_topic":"$this/dry_level","name":"Dry level","icon":"mdi:water-percent","device_class":"enum","options":labels(DRY_LEVEL)})),
            ("temp".into(), json!({"platform":"sensor","unique_id":"$deviceid-temp","state_topic":"$this/temp","name":"Temperature","icon":"mdi:thermometer","device_class":"enum","options":labels(TEMP)})),
            ("time_dry_setting".into(), json!({"platform":"sensor","unique_id":"$deviceid-time_dry_setting","state_topic":"$this/time_dry_setting","name":"Time Dry setting","icon":"mdi:timer","device_class":"duration","unit_of_measurement":"min"})),
            ("more_less_time".into(), json!({"platform":"sensor","unique_id":"$deviceid-more_less_time","state_topic":"$this/more_less_time","name":"More/Less Time","icon":"mdi:clock-edit-outline","device_class":"duration","unit_of_measurement":"min"})),
            ("load_item".into(), json!({"platform":"sensor","unique_id":"$deviceid-load_item","state_topic":"$this/load_item","name":"Load items","icon":"mdi:tshirt-crew"})),
            ("signal".into(), json!({"platform":"sensor","unique_id":"$deviceid-signal","state_topic":"$this/signal","name":"Signal","icon":"mdi:volume-high","device_class":"enum","options":labels(SIGNAL),"entity_category":"diagnostic"})),
            ("wrinkle_care".into(), json!({"platform":"binary_sensor","unique_id":"$deviceid-wrinkle_care","state_topic":"$this/wrinkle_care","name":"Wrinkle Care","icon":"mdi:iron-outline"})),
            ("damp_dry_signal".into(), json!({"platform":"binary_sensor","unique_id":"$deviceid-damp_dry_signal","state_topic":"$this/damp_dry_signal","name":"Damp Dry Signal","icon":"mdi:water-alert-outline"})),
            ("reduce_static".into(), json!({"platform":"binary_sensor","unique_id":"$deviceid-reduce_static","state_topic":"$this/reduce_static","name":"Reduce Static","icon":"mdi:lightning-bolt-outline"})),
            ("child_lock".into(), json!({"platform":"binary_sensor","unique_id":"$deviceid-child_lock","state_topic":"$this/child_lock","name":"Control Lock","icon":"mdi:lock","entity_category":"diagnostic"})),
            ("drum_light".into(), json!({"platform":"binary_sensor","unique_id":"$deviceid-drum_light","state_topic":"$this/drum_light","name":"Drum Light","icon":"mdi:lightbulb","entity_category":"diagnostic"})),
            ("energy_saver".into(), json!({"platform":"binary_sensor","unique_id":"$deviceid-energy_saver","state_topic":"$this/energy_saver","name":"Energy Saver","icon":"mdi:leaf"})),
            ("energy_saver_auto".into(), json!({"platform":"binary_sensor","unique_id":"$deviceid-energy_saver_auto","state_topic":"$this/energy_saver_auto","name":"Energy Saver (auto)","icon":"mdi:leaf-circle","entity_category":"diagnostic"})),
            ("turbo_steam".into(), json!({"platform":"binary_sensor","unique_id":"$deviceid-turbo_steam","state_topic":"$this/turbo_steam","name":"TurboSteam","icon":"mdi:kettle-steam"})),
            ("ai".into(), json!({"platform":"binary_sensor","unique_id":"$deviceid-ai","state_topic":"$this/ai","name":"AI","icon":"mdi:brain","entity_category":"diagnostic"})),
            ("remote_start".into(), json!({"platform":"binary_sensor","unique_id":"$deviceid-remote_start","state_topic":"$this/remote_start","name":"Remote Start","icon":"mdi:cellphone-wireless","entity_category":"diagnostic"})),
        ]
        .into_iter()
        .collect();
        core.set_config(cfg);

        let this = Arc::new(Self { core });
        let dev = this.clone();
        thinq.on_data(Box::new(move |data| {
            if let Some(inner) = dev.core.process_data_envelope(data) {
                if let Some(status) = process_common_status(inner, CLASS_BYTE, STATUS_LENGTH) {
                    dev.process_status(status);
                }
            }
        }));
        this
    }

    fn process_status(&self, status: &[u8]) {
        let rec = &status[1..];
        if rec[0] != RECORD_MARKER {
            return;
        }
        let phase = rec[PHASE_OFFSET];
        let is_off = phase == PHASE_OFF;
        let course = rec[COURSE_OFFSET];

        self.core.publish_on_off("power", !is_off);
        self.core
            .publish_property("status", named(STATUS, phase).unwrap_or("None").into());
        self.core
            .publish_property("course", named(COURSE, course).unwrap_or("None").into());
        let rem = if is_off {
            0
        } else {
            i64::from(rec[TIME_HOUR_OFFSET]) * 60 + i64::from(rec[TIME_MIN_OFFSET])
        };
        let ini = if is_off {
            0
        } else {
            i64::from(rec[INITIAL_TIME_HOUR_OFFSET]) * 60 + i64::from(rec[INITIAL_TIME_MIN_OFFSET])
        };
        self.core
            .publish_property("remaining_time", PropertyValue::Int(rem));
        self.core
            .publish_property("initial_time", PropertyValue::Int(ini));
        self.core.publish_property(
            "dry_level",
            named(DRY_LEVEL, rec[DRY_LEVEL_OFFSET])
                .unwrap_or("None")
                .into(),
        );
        self.core.publish_property(
            "temp",
            named(TEMP, rec[TEMP_OFFSET]).unwrap_or("None").into(),
        );
        self.core.publish_property(
            "time_dry_setting",
            PropertyValue::Int(time_dry_minutes(rec)),
        );
        let more_less = if is_off {
            0
        } else {
            i64::from(rec[MORE_LESS_TIME_OFFSET] as i8)
        };
        self.core
            .publish_property("more_less_time", PropertyValue::Int(more_less));
        self.core.publish_property(
            "load_item",
            PropertyValue::Int(i64::from(rec[LOAD_ITEM_OFFSET])),
        );
        self.core.publish_property(
            "signal",
            named(SIGNAL, rec[SIGNAL_OFFSET]).unwrap_or("None").into(),
        );

        let flags = rec[FLAGS_OFFSET];
        self.core
            .publish_on_off("child_lock", (flags & FLAG_CHILD_LOCK) != 0);
        self.core
            .publish_on_off("reduce_static", (flags & FLAG_REDUCE_STATIC) != 0);
        self.core
            .publish_on_off("damp_dry_signal", (flags & FLAG_DAMP_DRY_SIGNAL) != 0);
        self.core
            .publish_on_off("wrinkle_care", (flags & FLAG_WRINKLE_CARE) != 0);
        self.core
            .publish_on_off("drum_light", (flags & FLAG_DRUM_LIGHT) != 0);

        let opt2 = rec[OPT2_OFFSET];
        self.core
            .publish_on_off("remote_start", (opt2 & OPT2_REMOTE_START) != 0);
        self.core
            .publish_on_off("energy_saver", (opt2 & OPT2_ENERGY_SAVER) != 0);
        self.core
            .publish_on_off("energy_saver_auto", (opt2 & OPT2_ENERGY_SAVER_AUTO) != 0);
        let turbo_steam = (opt2 & OPT2_TURBO_STEAM) != 0
            || course == COURSE_STEAM_FRESH
            || course == COURSE_STEAM_SANITARY;
        self.core.publish_on_off("turbo_steam", turbo_steam);
        self.core
            .publish_on_off("ai", (rec[OPT3_OFFSET] & OPT3_AI) != 0);
    }
}

impl DeviceHandler for Device {
    fn id(&self) -> &str {
        &self.core.id
    }
    fn start(&self) {
        self.core.send(STATUS_REQUEST);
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
    const MODEL_ID: &str = "UDV_TI4441_US";

    const EB_OFF_AFTER_END: &str = "aa2330eb001b000001000100000000000000000040a80001980400000064000000bbbb";
    const NORMAL: &str = "aa4030ec001b01001e001e00000000000000000040a80000000000000064000000001b010106010603000304000000000040aa000000000000006400000079bb";
    const STEAM_FRESH: &str = "aa4030ec001b01003b003b1a000505000000000000a80000000064000064000000001b01000a000a15000004000000000000a80000000000000264000000d6bb";
    const TIME_DRY_40: &str = "aa4030ec001b01001e001e03000104000000000040a80000000000000064000000001b010028002812000005030000000040a80000000000000064000000d1bb";
    const LESS_TIME_MINUS_5: &str = "aa4030ec001b01001e001e12000005020000000000a80000000000000064000000001b0100190019120000050200fb000000a80000000000000064000000a4bb";
    const ENERGY_SAVER_OFF_AI: &str = "aa4030ec001b010106010603000304000000000000aa0000000000000064000000001b01002900290300030400000000000028040000000000006400000005bb";
    const COOLING: &str = "aa4030ec001b320002000a15090004000000000000a900017b0100000264000000001b330001000915090004000000000000a9000193320000026400000009bb";

    fn make() -> (Arc<MockHaConnection>, Arc<MockThinq2Device>, Arc<dyn DeviceHandler>) {
        let ha = MockHaConnection::new();
        let meta = Metadata::new(MODEL_ID, MODEL_ID, "2.10.121");
        let thinq = MockThinq2Device::new(DEVICE_ID, meta.clone());
        let dev = create(ha.clone(), thinq.clone(), meta);
        (ha, thinq, dev)
    }

    fn prop(ha: &MockHaConnection, k: &str) -> Option<PropertyValue> {
        ha.device(DEVICE_ID)?.properties.get(k).cloned()
    }

    #[test]
    fn decodes_captures_withholds_errors_and_stays_read_only() {
        let (ha, thinq, dev) = make();
        let comps = ha.device(DEVICE_ID).unwrap().config.unwrap().components;
        assert!(!comps.contains_key("error"));
        assert!(!comps.contains_key("error_message"));
        assert!(!comps.contains_key("start"));
        assert_eq!(comps["wrinkle_care"]["platform"], json!("binary_sensor"));
        for c in comps.values() {
            assert!(c.get("command_topic").is_none());
        }

        thinq.emit_data(&hex_decode(EB_OFF_AFTER_END));
        assert_eq!(prop(&ha, "power"), Some("OFF".into()));
        assert_eq!(prop(&ha, "status"), Some("Off".into()));
        assert_eq!(prop(&ha, "drum_light"), Some("ON".into()));

        thinq.emit_data(&hex_decode(NORMAL));
        assert_eq!(prop(&ha, "course"), Some("Normal".into()));
        assert_eq!(prop(&ha, "dry_level"), Some("Normal".into()));
        assert_eq!(prop(&ha, "temp"), Some("Mid High".into()));
        assert_eq!(prop(&ha, "remaining_time"), Some(PropertyValue::Int(66)));
        assert_eq!(prop(&ha, "energy_saver"), Some("ON".into()));
        assert_eq!(prop(&ha, "energy_saver_auto"), Some("ON".into()));

        thinq.emit_data(&hex_decode(STEAM_FRESH));
        assert_eq!(prop(&ha, "course"), Some("Steam Fresh".into()));
        assert_eq!(prop(&ha, "load_item"), Some(PropertyValue::Int(2)));
        assert_eq!(prop(&ha, "turbo_steam"), Some("ON".into()));

        thinq.emit_data(&hex_decode(TIME_DRY_40));
        assert_eq!(prop(&ha, "time_dry_setting"), Some(PropertyValue::Int(40)));

        thinq.emit_data(&hex_decode(LESS_TIME_MINUS_5));
        assert_eq!(prop(&ha, "more_less_time"), Some(PropertyValue::Int(-5)));
        assert_eq!(prop(&ha, "remaining_time"), Some(PropertyValue::Int(25)));

        thinq.emit_data(&hex_decode(ENERGY_SAVER_OFF_AI));
        assert_eq!(prop(&ha, "energy_saver"), Some("OFF".into()));
        assert_eq!(prop(&ha, "ai"), Some("ON".into()));

        thinq.emit_data(&hex_decode(COOLING));
        assert_eq!(prop(&ha, "status"), Some("Cooling".into()));
        assert_eq!(prop(&ha, "remaining_time"), Some(PropertyValue::Int(1)));

        thinq.reset_recorder();
        dev.set_property("start", "");
        assert!(thinq.outbox().is_empty());
    }
}
