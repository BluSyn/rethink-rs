//! F_V__F___W.B_1QEUK washer (AABB, 39-byte class `0x20` status records).
//!
//! A `0xEB` frame carries one record (the reply to the status query), a `0xEC`
//! frame the previous and the current one.

use crate::device_trait::DeviceHandler;
use crate::devices::washer_ctrl::{pub_error_status, pub_temp_spin, set_power_start_pause};
use crate::washer_common::{course_name, drying_mode, fy_base_components, install_components};
use rethink_core::device_base::{
    default_config, process_common_status, process_enveloped_status, AabbDeviceCore,
};
use rethink_core::{hex_decode, HaConnection, Metadata, Thinq2Device};
use serde_json::json;
use std::sync::Arc;

const RECORD_LEN: usize = 39;

// SmartCourse entries from modelJSON (ControlWifi.WMDownload, opcode F0 25):
// F0 25 03 15 <course> <soil> <spin> <temp> <rinse> <dry> 00 00 <load> <opts> 00 00 <smartCourse> 00 00 00
const DOWNLOAD_COURSES: &[(u8, &str, &str)] = &[
    (0x47, "Baby Care", "F025031501030706020000000050000047000000"),
    (0x4a, "Lingerie", "F02503152003050201000000000000004A000000"),
    (0x4d, "Cold Wash", "F02503150103FF0101000000000000004D000000"),
    (0x64, "Rinse + Spin", "F02503150E03FF00010000000000000064000000"),
    (0x34, "Kids Wear", "F025031501030906010000000040000034000000"),
    (0x36, "Swimming Wear", "F02503151B030202010000000000000036000000"),
    (0x37, "Rainy Season", "F02503150103FF04010000000000000037000000"),
    (0x39, "Jeans", "F02503152003FF02010000000000000039000000"),
    (0x3b, "Sweat Stain", "F02503150103FF0401000000000000003B000000"),
    (0x3c, "Deodorization", "F02503150D00000000000000038000003C000000"),
    (0x3f, "Colour Protection", "F02503152003050201000000000000003F000000"),
    (0x65, "Lightly Soiled Items", "F02503151B030202010000000000000065000000"),
    (0x66, "Minimize Detergent Residue", "F02503150103FF04020000000000000066000000"),
    (0x6a, "Refresh", "F02503150D00000000000000038000006A000000"),
    (0x6b, "Sleeve Hems and Collars", "F02503150103070601000000004000006B000000"),
    (0x6c, "Juice and Food Stains", "F02503150103070401000000004000006C000000"),
    (0x71, "Quick Tub Clean", "F025031530030201000000000000000071000000"),
    (0x79, "Drain", "F025031517000100000000000000000079000000"),
    (0x7a, "Spin", "F02503151700FF0000000000000000007A000000"),
    (0x43, "Dry 30", "F025031518000000000300000000000043000000"),
    (0x44, "Dry 60", "F025031518000000000400000000000044000000"),
    (0x45, "Turbo Dry", "F025031518000000000200000000000045000000"),
    (0x46, "Shirt Dry", "F025031518000000000A00000000000046000000"),
    (0x42, "Quick Wash + Dry", "F025031524030703010300000000000042000000"),
    (0x81, "Duvet", "F025031505030701010000000000000081000000"),
    (0x82, "Sportswear", "F025031508030504010000000000000082000000"),
];

pub struct Device {
    core: Arc<AabbDeviceCore>,
    cotton_plus_0x04: bool,
}

impl Device {
    pub fn new(ha: Arc<dyn HaConnection>, thinq: Arc<dyn Thinq2Device>, meta: Metadata) -> Arc<Self> {
        Self::with_options(ha, thinq, meta, false)
    }

    pub(crate) fn with_options(
        ha: Arc<dyn HaConnection>,
        thinq: Arc<dyn Thinq2Device>,
        meta: Metadata,
        cotton_plus_0x04: bool,
    ) -> Arc<Self> {
        let core = AabbDeviceCore::new(ha, thinq.clone());
        let this = Arc::new(Self {
            core: core.clone(),
            cotton_plus_0x04,
        });

        let mut base = default_config(&meta, Some(json!({"name": "LG Washer"})));
        install_components(&mut base, fy_base_components(crate::washer_common::FY_REFRESH));
        let dl_options: Vec<&str> = DOWNLOAD_COURSES.iter().map(|(_, n, _)| *n).collect();
        install_components(
            &mut base,
            [
                ("drying_mode", json!({"platform":"sensor","unique_id":"$deviceid-drying-mode","state_topic":"$this/drying_mode","name":"Drying mode","icon":"mdi:tumble-dryer"})),
                ("cycles", json!({"platform":"sensor","unique_id":"$deviceid-cycles","state_topic":"$this/cycles","name":"Cycle count","icon":"mdi:counter"})),
                ("energy", json!({"platform":"sensor","unique_id":"$deviceid-energy","state_topic":"$this/energy","name":"Energy","icon":"mdi:lightning-bolt","device_class":"energy","state_class":"total_increasing","unit_of_measurement":"Wh"})),
                ("downloaded_course", json!({"platform":"select","unique_id":"$deviceid-downloaded_course","state_topic":"$this/downloaded_course","command_topic":"$this/downloaded_course/set","name":"Downloaded cycle","icon":"mdi:cloud-download-outline","options":dl_options})),
            ],
        );
        core.set_config(base);

        let t = this.clone();
        thinq.on_data(Box::new(move |data| {
            if let Some(inner) = t.core.process_data_envelope(data) {
                t.process_aabb(inner);
            }
        }));
        this
    }

    fn process_aabb(&self, buf: &[u8]) {
        if let Some(rec) = process_common_status(buf, 0x20, RECORD_LEN) {
            self.process_status(rec);
            return;
        }
        // F_V__F___W.B_2QEUK (LG V9WD128H2B) and F_V__F___W.B__QEUK (CV9011EC4) send
        // the same 39-byte record inside the 0x20 0x0a envelope.
        if let Some(rec) = process_enveloped_status(buf, 0x20, RECORD_LEN) {
            self.process_status(rec);
        }
    }

    fn process_status(&self, buf: &[u8]) {
        let status = buf[2];
        let time_remain = buf[3] as i64 * 60 + buf[4] as i64;
        let time_initial = buf[5] as i64 * 60 + buf[6] as i64;
        let course = buf[7];
        let error = buf[8];
        let spin = buf[10];
        let temp = buf[11];
        let drying_mode_b = buf[13];
        let lock_status = buf[17];
        let cycles = buf[23] as i64;
        let downloaded_course = buf[25];
        let energy = buf[30] as i64 * 256 + buf[31] as i64;

        self.core.publish_on_off("power", status > 0);
        pub_error_status(&self.core, error, status, crate::washer_common::fy_refresh_name);
        let course_label = if self.cotton_plus_0x04 && course == 0x04 {
            "Cotton+"
        } else {
            course_name(course as u32).unwrap_or("None")
        };
        self.core.publish_property("course", course_label.into());
        pub_temp_spin(&self.core, temp, spin);
        self.core.publish_property(
            "drying_mode",
            drying_mode(drying_mode_b as u32).unwrap_or("None").into(),
        );
        self.core.publish_property("cycles", cycles.into());
        if downloaded_course != 0 {
            let dl_name = DOWNLOAD_COURSES
                .iter()
                .find(|(c, _, _)| *c == downloaded_course)
                .map(|(_, n, _)| *n)
                .unwrap_or("None");
            self.core
                .publish_property("downloaded_course", dl_name.into());
        }
        self.core.publish_on_off("remote_start", lock_status & 2 != 0);
        self.core.publish_on_off("door_lock", lock_status & 0x40 == 0);
        self.core
            .publish_property("initial_time", time_initial.into());
        self.core
            .publish_property("remaining_time", time_remain.into());
        self.core.publish_property("energy", energy.into());
    }

    pub fn set_property(&self, prop: &str, mqtt_value: &str) {
        if prop == "downloaded_course" {
            if let Some((_, _, payload)) = DOWNLOAD_COURSES.iter().find(|(_, n, _)| *n == mqtt_value)
            {
                self.core.send(&hex_decode(payload));
            }
            return;
        }
        set_power_start_pause(&self.core, prop, mqtt_value);
    }
}

impl DeviceHandler for Device {
    fn id(&self) -> &str {
        &self.core.id
    }
    fn start(&self) {
        crate::devices::washer_ctrl::request_status(&self.core);
    }
    fn drop_device(&self) {
        self.core.drop_device();
    }
    fn set_property(&self, prop: &str, value: &str) {
        Device::set_property(self, prop, value);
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
    use crate::test_support::eb_from_ec;
    use rethink_core::{hex_decode, hex_encode, MockHaConnection, MockThinq2Device};

    const DEVICE_ID: &str = "test-id";
    fn meta() -> Metadata { Metadata::new("F_V__F___W.B_1QEUK", "F_V__F___W.B_1QEUK", "2.10.123") }
    fn make() -> (std::sync::Arc<MockHaConnection>, std::sync::Arc<MockThinq2Device>, std::sync::Arc<Device>) {
        let ha = MockHaConnection::new();
        let thinq = MockThinq2Device::new(DEVICE_ID, meta());
        let dev = Device::new(ha.clone(), thinq.clone(), meta());
        (ha, thinq, dev)
    }
    fn prop(ha: &MockHaConnection, n: &str) -> Option<String> {
        ha.device(DEVICE_ID)?.properties.get(n).map(|p| p.as_string())
    }
    fn decode(frame: &str) -> std::sync::Arc<MockHaConnection> {
        let (ha, thinq, _) = make();
        thinq.emit_data(&hex_decode(frame));
        ha
    }

    const SAMPLE_INITIAL: &str = "AA5420EC002500000000000000000000000000000000000000010036006400000000000000000000000000002501000000000000000000000000000000000000000036006400000000000000000000000000DFBB";
    const SAMPLE_INITIAL_WASH_1200_40C_DRY_AUTO: &str = "AA5420EC00250101000100180000000000020000000000000600001000640000000000000000000000000000250104380438130003090401020000000000000400001000640000040000000000000000000053BB";
    const SAMPLE_INITIAL_COTTON_1000_40C_TURBO_WASH_DRY_1H: &str = "AA5420EC002501040C040C0100030904010400000000010002000010006400000400000000000000000000002501030603060100030704010400000100010002000010006400000400000000000000000000FCBB";
    const SAMPLE_RUNNING_QUICK_400_40C: &str = "AA5420EC002506001300140C00030204010000000142200001010036006400000100000E00000000000000002506001300140C00030204010000000142200001010036006400000100000F00000000000000A2BB";
    const SAMPLE_RINSING_QUICK_400_40C: &str = "AA5420EC002507000A00140C0003020001000000014200000106003600640000010000B900000000000000002507000A00140C0003020001000000014200000106003600640000010000BA00000000000000AABB";
    const SAMPLE_SPINNING_QUICK_400_40C: &str = "AA5420EC002507000600140C0003020001000000014200000106003600640000010000BC00000000000000002508000500140C0000020000000000004200000107003600640000010000BC00000000000000ADBB";
    const SAMPLE_END_QUICK_400_40C: &str = "AA5420EC002508000100140C0000020000000000004200000107003600640000010000BF0000000000000000250A000000140C0000000000000000000000000108003600640000010000BF00000000000000E5BB";
    const SAMPLE_POWER_OFF: &str = "AA5420EC00250A000000140C0000000000000000000000000108003600640000010000BF00000000000000002500000000140C000000000000000000000000010A003600640000010000BF0000000000000033BB";

    const WRITE_INIT: &str = "AA0EF0ED1121010000001800B5BB";
    const WRITE_POWER_ON: &str = "AA08F02A010098BB";
    const WRITE_POWER_OFF: &str = "AA09F0240101009CBB";
    const WRITE_PAUSE: &str = "AA09F02404010099BB";
    const WRITE_START: &str = "AA09F02405010098BB";

    #[test]
    fn config_exposes_expected_components() {
        let (ha, _, _) = make();
        let devinfo = ha.device(DEVICE_ID).unwrap();
        let comps = &devinfo.config.as_ref().unwrap().components;
        for c in [
            "power",
            "start",
            "pause",
            "status",
            "error",
            "error_message",
            "course",
            "temp",
            "spin",
            "drying_mode",
            "cycles",
            "remote_start",
            "door_lock",
            "energy",
            "initial_time",
            "remaining_time",
        ] {
            assert!(comps.contains_key(c), "component {c} present");
        }
        let status_options = comps["status"]["options"].as_array().unwrap();
        assert!(status_options.contains(&json!("Washing")));
        assert!(status_options.contains(&json!("Error")));
    }

    #[test]
    fn write_downloaded_course_drain_emits_f025() {
        let (_, thinq, dev) = make();
        thinq.reset_recorder();
        dev.set_property("downloaded_course", "Drain");
        assert_eq!(
            hex_encode(&thinq.outbox()[0]),
            "AA18F025031517000100000000000000000079000000D5BB"
        );
    }

    #[test]
    fn initial_state_decodes_status_time_and_error() {
        let ha = decode(SAMPLE_INITIAL);
        assert_eq!(prop(&ha, "power").as_deref(), Some("ON"));
        assert_eq!(prop(&ha, "status").as_deref(), Some("Standby"));
        assert_eq!(prop(&ha, "error").as_deref(), Some("OFF"));
        assert_eq!(prop(&ha, "error_message").as_deref(), Some("OK"));
        assert_eq!(prop(&ha, "remaining_time").as_deref(), Some("0"));
        assert_eq!(prop(&ha, "initial_time").as_deref(), Some("0"));
        assert_eq!(prop(&ha, "drying_mode").as_deref(), Some("Off"));
        assert_eq!(prop(&ha, "cycles").as_deref(), Some("54"));
        assert_eq!(prop(&ha, "downloaded_course").as_deref(), Some("Rinse + Spin"));
        assert_eq!(prop(&ha, "energy").as_deref(), Some("0"));
        assert_eq!(prop(&ha, "remote_start").as_deref(), Some("OFF"));
        assert_eq!(prop(&ha, "door_lock").as_deref(), Some("ON"));
    }

    #[test]
    fn initial_wash_and_dry_auto() {
        let ha = decode(SAMPLE_INITIAL_WASH_1200_40C_DRY_AUTO);
        assert_eq!(prop(&ha, "power").as_deref(), Some("ON"));
        assert_eq!(prop(&ha, "status").as_deref(), Some("Standby"));
        assert_eq!(prop(&ha, "course").as_deref(), Some("Wash + Dry"));
        assert_eq!(prop(&ha, "error").as_deref(), Some("OFF"));
        assert_eq!(prop(&ha, "error_message").as_deref(), Some("OK"));
        assert_eq!(prop(&ha, "remaining_time").as_deref(), Some("296"));
        assert_eq!(prop(&ha, "initial_time").as_deref(), Some("296"));
        assert_eq!(prop(&ha, "spin").as_deref(), Some("1200 rpm"));
        assert_eq!(prop(&ha, "temp").as_deref(), Some("40 °C"));
        assert_eq!(prop(&ha, "drying_mode").as_deref(), Some("Auto"));
        assert_eq!(prop(&ha, "cycles").as_deref(), Some("16"));
        assert_eq!(prop(&ha, "energy").as_deref(), Some("0"));
        assert_eq!(prop(&ha, "remote_start").as_deref(), Some("OFF"));
        assert_eq!(prop(&ha, "door_lock").as_deref(), Some("ON"));
    }

    #[test]
    fn initial_cotton_turbowash_dry_1h() {
        let ha = decode(SAMPLE_INITIAL_COTTON_1000_40C_TURBO_WASH_DRY_1H);
        assert_eq!(prop(&ha, "power").as_deref(), Some("ON"));
        assert_eq!(prop(&ha, "status").as_deref(), Some("Standby"));
        assert_eq!(prop(&ha, "course").as_deref(), Some("Cotton"));
        assert_eq!(prop(&ha, "error").as_deref(), Some("OFF"));
        assert_eq!(prop(&ha, "error_message").as_deref(), Some("OK"));
        assert_eq!(prop(&ha, "remaining_time").as_deref(), Some("186"));
        assert_eq!(prop(&ha, "initial_time").as_deref(), Some("186"));
        assert_eq!(prop(&ha, "spin").as_deref(), Some("1000 rpm"));
        assert_eq!(prop(&ha, "temp").as_deref(), Some("40 °C"));
        assert_eq!(prop(&ha, "drying_mode").as_deref(), Some("01:00"));
        assert_eq!(prop(&ha, "cycles").as_deref(), Some("16"));
        assert_eq!(prop(&ha, "energy").as_deref(), Some("0"));
        assert_eq!(prop(&ha, "remote_start").as_deref(), Some("OFF"));
        assert_eq!(prop(&ha, "door_lock").as_deref(), Some("ON"));
    }

    #[test]
    fn running_with_door_locked_and_remote_start() {
        let ha = decode(SAMPLE_RUNNING_QUICK_400_40C);
        assert_eq!(prop(&ha, "status").as_deref(), Some("Washing"));
        assert_eq!(prop(&ha, "course").as_deref(), Some("Quick 14"));
        assert_eq!(prop(&ha, "spin").as_deref(), Some("400 rpm"));
        assert_eq!(prop(&ha, "temp").as_deref(), Some("40 °C"));
        assert_eq!(prop(&ha, "drying_mode").as_deref(), Some("Off"));
        assert_eq!(prop(&ha, "initial_time").as_deref(), Some("20"));
        assert_eq!(prop(&ha, "remaining_time").as_deref(), Some("19"));
        assert_eq!(prop(&ha, "remote_start").as_deref(), Some("ON"));
        assert_eq!(prop(&ha, "door_lock").as_deref(), Some("OFF"));
        assert_eq!(prop(&ha, "energy").as_deref(), Some("15"));
    }

    #[test]
    fn rinsing_state() {
        let ha = decode(SAMPLE_RINSING_QUICK_400_40C);
        assert_eq!(prop(&ha, "status").as_deref(), Some("Rinsing"));
        assert_eq!(prop(&ha, "remaining_time").as_deref(), Some("10"));
        assert_eq!(prop(&ha, "energy").as_deref(), Some("186"));
    }

    #[test]
    fn spinning_state() {
        let ha = decode(SAMPLE_SPINNING_QUICK_400_40C);
        assert_eq!(prop(&ha, "status").as_deref(), Some("Spinning"));
        assert_eq!(prop(&ha, "remaining_time").as_deref(), Some("5"));
        assert_eq!(prop(&ha, "energy").as_deref(), Some("188"));
    }

    #[test]
    fn end_state() {
        let ha = decode(SAMPLE_END_QUICK_400_40C);
        assert_eq!(prop(&ha, "status").as_deref(), Some("End"));
        assert_eq!(prop(&ha, "remaining_time").as_deref(), Some("0"));
        assert_eq!(prop(&ha, "door_lock").as_deref(), Some("ON"));
        assert_eq!(prop(&ha, "remote_start").as_deref(), Some("OFF"));
        assert_eq!(prop(&ha, "energy").as_deref(), Some("191"));
    }

    #[test]
    fn power_off_transition() {
        let ha = decode(SAMPLE_POWER_OFF);
        assert_eq!(prop(&ha, "power").as_deref(), Some("OFF"));
        assert_eq!(prop(&ha, "status").as_deref(), Some("Off"));
    }

    #[test]
    fn frames_without_aabb_envelope_are_ignored() {
        let (ha, thinq, _) = make();
        let before = prop(&ha, "power");
        thinq.emit_data(&hex_decode("001122"));
        assert_eq!(prop(&ha, "power"), before);
    }

    #[test]
    fn frames_with_wrong_inner_length_are_ignored() {
        let (ha, thinq, _) = make();
        let before = prop(&ha, "power");
        thinq.emit_data(&hex_decode("AA08200A01020304BB"));
        assert_eq!(prop(&ha, "power"), before);
    }

    #[test]
    fn start_sends_the_status_query() {
        let (_ha, thinq, dev) = make();
        thinq.reset_recorder();
        DeviceHandler::start(dev.as_ref());
        assert_eq!(thinq.outbox().len(), 1);
        assert_eq!(hex_encode(&thinq.outbox()[0]), WRITE_INIT);
    }

    #[test]
    fn write_power_on() {
        let (_ha, thinq, dev) = make();
        thinq.reset_recorder();
        dev.set_property("power", "ON");
        assert_eq!(hex_encode(&thinq.outbox()[0]), WRITE_POWER_ON);
    }

    #[test]
    fn write_power_off() {
        let (_ha, thinq, dev) = make();
        thinq.reset_recorder();
        dev.set_property("power", "OFF");
        assert_eq!(hex_encode(&thinq.outbox()[0]), WRITE_POWER_OFF);
    }

    #[test]
    fn write_pause() {
        let (_ha, thinq, dev) = make();
        thinq.reset_recorder();
        dev.set_property("pause", "");
        assert_eq!(hex_encode(&thinq.outbox()[0]), WRITE_PAUSE);
    }

    #[test]
    fn write_start() {
        let (_ha, thinq, dev) = make();
        thinq.reset_recorder();
        dev.set_property("start", "");
        assert_eq!(hex_encode(&thinq.outbox()[0]), WRITE_START);
    }

    #[test]
    fn write_to_unknown_property_sends_nothing() {
        let (_ha, thinq, dev) = make();
        thinq.reset_recorder();
        dev.set_property("does-not-exist", "whatever");
        assert!(thinq.outbox().is_empty());
    }

    #[test]
    fn eb_reply_and_unmapped_codes() {
        let (ha, thinq, _) = make();
        thinq.emit_data(&eb_from_ec(
            &hex_decode(SAMPLE_INITIAL_COTTON_1000_40C_TURBO_WASH_DRY_1H),
            RECORD_LEN,
        ));
        assert_eq!(prop(&ha, "course").as_deref(), Some("Cotton"));
        assert_eq!(prop(&ha, "drying_mode").as_deref(), Some("01:00"));

        let mut frame = hex_decode(SAMPLE_RUNNING_QUICK_400_40C);
        let rec = 2 + 2 + RECORD_LEN;
        frame[rec + 7] = 0xff; // course
        frame[rec + 8] = 0x0a; // error code without a label
        frame[rec + 13] = 0xff; // drying mode
        thinq.emit_data(&frame);
        for p in ["course", "error_message", "drying_mode"] {
            assert_eq!(prop(&ha, p).as_deref(), Some("None"), "{p}");
        }
    }

    // LG V9WD128H2B (F_V__F___W.B_2QEUK, sw 2.11.224): enveloped 39-byte records.
    const V9_STANDBY: &str = "AAFF200A0060001054000100EC004E000001000000000000000000000000000000000000000000006400000000000000000000000000000001000E000E0C000302020100000001000000000000000064000001000000000000000000006995BB";
    const V9_WASHING: &str = "AAFF200A0060001088000100EC004E000006000D000E0C00030202010000000142200001010000006400000100000000000000000000000006000C000E0C00030202010000000142200001010000006400000100000000000000000000BC41BB";
    const V9_RINSING: &str = "AAFF200A006000110C000100EC004E0000070009000E0C000302000100000001420000010600000064000001000022000000000000000000070008000E0C00030200010000000142000001060000006400000100002200000000000000E04CBB";
    const V9_SPINNING: &str = "AAFF200A0060001187000100EC004E0000080004000E0C000002000000000000420000010700000064000001000025000000000000000000080003000E0C00000200000000000042000001070000006400000100002500000000000000F216BB";
    const V9_END: &str = "AAFF200A00600011C2000100EC004E0000080001000E0C0000020000000000004200000107000000640000010000270000000000000000000A0000000E0C00000000000000000040000001080000006400000100002700000000000000C395BB";
    const V9_OFF: &str = "AAFF200A00600011D4000100EC004E00000A0000000E0C000000000000000000000000010800000064000001000027000000000000000000000000000E0C000000000000000000000000000A00000064000001000027000000000000004791BB";

    #[test]
    fn v9wd128h2b_alias_decodes_enveloped_quick_wash_cycle() {
        let canonical = crate::registry::t2_factory("F_V__F___W.B_1QEUK").unwrap();
        let alias = crate::registry::t2_factory("F_V__F___W.B_2QEUK").unwrap();
        assert!(std::ptr::fn_addr_eq(canonical, alias));

        let ha = MockHaConnection::new();
        let m = Metadata::new("F_V__F___W.B_2QEUK", "F_V__F___W.B_2QEUK", "2.11.224");
        let thinq = MockThinq2Device::new(DEVICE_ID, m.clone());
        let _dev = Device::new(ha.clone(), thinq.clone(), m);

        thinq.emit_data(&hex_decode(V9_STANDBY));
        assert_eq!(prop(&ha, "power").as_deref(), Some("ON"));
        assert_eq!(prop(&ha, "status").as_deref(), Some("Standby"));
        assert_eq!(prop(&ha, "initial_time").as_deref(), Some("14"));
        assert_eq!(prop(&ha, "remaining_time").as_deref(), Some("14"));
        assert_eq!(prop(&ha, "error").as_deref(), Some("OFF"));

        thinq.emit_data(&hex_decode(V9_WASHING));
        assert_eq!(prop(&ha, "status").as_deref(), Some("Washing"));
        assert_eq!(prop(&ha, "remaining_time").as_deref(), Some("12"));
        assert_eq!(prop(&ha, "course").as_deref(), Some("Quick 14"));
        assert_eq!(prop(&ha, "temp").as_deref(), Some("20 °C"));
        assert_eq!(prop(&ha, "spin").as_deref(), Some("400 rpm"));
        assert_eq!(prop(&ha, "remote_start").as_deref(), Some("ON"));
        assert_eq!(prop(&ha, "door_lock").as_deref(), Some("OFF"));

        thinq.emit_data(&hex_decode(V9_RINSING));
        assert_eq!(prop(&ha, "status").as_deref(), Some("Rinsing"));
        assert_eq!(prop(&ha, "remaining_time").as_deref(), Some("8"));

        thinq.emit_data(&hex_decode(V9_SPINNING));
        assert_eq!(prop(&ha, "status").as_deref(), Some("Spinning"));
        assert_eq!(prop(&ha, "remaining_time").as_deref(), Some("3"));

        thinq.emit_data(&hex_decode(V9_END));
        assert_eq!(prop(&ha, "status").as_deref(), Some("End"));

        thinq.emit_data(&hex_decode(V9_OFF));
        assert_eq!(prop(&ha, "power").as_deref(), Some("OFF"));
        assert_eq!(prop(&ha, "status").as_deref(), Some("Off"));
        assert_eq!(prop(&ha, "energy").as_deref(), Some("39"));
        assert_eq!(prop(&ha, "door_lock").as_deref(), Some("ON"));
    }
}
