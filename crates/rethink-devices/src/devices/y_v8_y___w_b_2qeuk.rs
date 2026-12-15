//! Y_V8_Y___W.B_2QEUK — LG F2WR709S2W / F4WR7009SYW front-load washers.
//!
//! A complete Cotton cycle confirmed the Y_V8_Y___W.B32QEUK telemetry and core
//! command layout, so this is that handler with fewer controls plus native
//! `F0 25` download presets (`Small Load`, `Drain`, `Sleeve Hems and Collars`,
//! `Baby Care`). Pause worked only while Remote Start was armed and the washer
//! rejected every Start/resume; Delay End and the wash-option switches were not
//! validated. Those entities are withdrawn from discovery and their commands
//! are ignored.
//!
//! Port of upstream PRs #265 and #397.

use crate::device_trait::DeviceHandler;
use crate::devices::y_v8_y___w_b32qeuk::{Device as V8, Extension};
use crate::washer_common::{smart_course_name, SMART_COURSES};
use rethink_core::{HaConnection, Metadata, Thinq2Device};
use rethink_util::sync::Mutex;
use serde_json::{json, Map, Value};
use std::sync::Arc;

/// Withheld controls and their platforms. HA removes a component whose discovery
/// carries only `platform`.
const WITHHELD: &[(&str, &str)] = &[
    ("start", "button"),
    ("pause", "button"),
    ("set_delay_end", "number"),
    ("set_steam", "switch"),
    ("set_prewash", "switch"),
    ("set_turbowash", "switch"),
    ("set_crease_care", "switch"),
    ("set_steam_softener", "switch"),
    ("set_medic_rinse", "switch"),
];

// LG-app captures on the F4WR7009SYW, plus the Small Load variant read back after a power cycle.
// [course, soil, spin, temperature, rinse, options, smart_course]
const DOWNLOAD_PRESETS: &[(&str, [u8; 7])] = &[
    ("Small Load", [0x0c, 3, 2, 2, 1, 0x01, 0x49]),
    ("Small Load (30 °C)", [0x0c, 3, 2, 3, 1, 0x01, 0x49]),
    ("Drain", [0x17, 0, 1, 0, 0, 0x00, 0x79]),
    ("Sleeve Hems and Collars", [0x01, 3, 7, 6, 1, 0x40, 0x6b]),
    ("Baby Care", [0x01, 3, 7, 6, 2, 0x50, 0x47]),
];

struct VivaceExt {
    download_preset: Mutex<&'static str>,
}

impl Default for VivaceExt {
    fn default() -> Self {
        Self {
            download_preset: Mutex::new("Small Load"),
        }
    }
}

impl Extension for VivaceExt {
    fn components(&self, components: &mut Map<String, Value>) {
        for (key, platform) in WITHHELD {
            components.insert(key.to_string(), json!({ "platform": platform }));
        }
        let smart_options: Vec<&str> = SMART_COURSES.iter().map(|(_, n)| *n).collect();
        let preset_options: Vec<&str> = DOWNLOAD_PRESETS.iter().map(|(n, _)| *n).collect();
        components.insert(
            "stored_downloaded_course".into(),
            json!({
                "platform": "sensor",
                "unique_id": "$deviceid-stored_downloaded_course",
                "state_topic": "$this/stored_downloaded_course",
                "name": "Stored downloaded program",
                "device_class": "enum",
                "options": smart_options,
            }),
        );
        components.insert(
            "set_download_preset".into(),
            json!({
                "platform": "select",
                "unique_id": "$deviceid-set_download_preset",
                "state_topic": "$this/set_download_preset",
                "command_topic": "$this/set_download_preset/set",
                "name": "Preset to download",
                "options": preset_options,
            }),
        );
        components.insert(
            "download_preset".into(),
            json!({
                "platform": "button",
                "unique_id": "$deviceid-download_preset",
                "command_topic": "$this/download_preset/set",
                "payload_press": "",
                "name": "Download preset",
                "icon": "mdi:download",
            }),
        );
    }

    fn process_state(&self, dev: &V8, s: &[u8]) {
        let stored = s.get(25).copied().and_then(smart_course_name).unwrap_or("None");
        dev.core()
            .publish_property("stored_downloaded_course", stored.into());
        let preset = *self.download_preset.lock();
        dev.core()
            .publish_property("set_download_preset", preset.into());
    }

    fn set_property(&self, dev: &V8, prop: &str, value: &str) -> bool {
        if prop == "set_download_preset" {
            if let Some(&(name, _)) = DOWNLOAD_PRESETS.iter().find(|(n, _)| *n == value) {
                *self.download_preset.lock() = name;
                dev.core().publish_property(prop, name.into());
            }
            return true;
        }
        if prop == "download_preset" {
            let selected = *self.download_preset.lock();
            if let Some(&(_, [course, soil, spin, temperature, rinse, options, smart_course])) =
                DOWNLOAD_PRESETS.iter().find(|(n, _)| *n == selected)
            {
                // Writes the Download slot without starting a wash.
                dev.core().send(&[
                    0xf0,
                    0x25,
                    0x03,
                    0x15, // length field from LG's WMDownload schema
                    course,
                    soil,
                    spin,
                    temperature,
                    rinse,
                    0,
                    0,
                    0,
                    0,
                    options,
                    0,
                    0,
                    smart_course,
                    0,
                    0,
                    0,
                ]);
            }
            return true;
        }
        WITHHELD.iter().any(|(key, _)| *key == prop)
    }
}

pub fn create(
    ha: Arc<dyn HaConnection>,
    thinq: Arc<dyn Thinq2Device>,
    meta: Metadata,
) -> Arc<dyn DeviceHandler> {
    V8::with_extension(ha, thinq, meta, VivaceExt::default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rethink_core::{hex_decode, hex_encode, MockHaConnection, MockThinq2Device};

    const DEVICE_ID: &str = "test-id";
    const MODEL_ID: &str = "Y_V8_Y___W.B_2QEUK";

    // Captured locally from an LG F2WR709S2W on 2026-10-24 while powered on and idle.
    // The physical panel showed no programme selected and the door and child locks were off.
    const SAMPLE_IDLE: &str = "AAFF200A0039009D73000100EB0027000001000000000000000000000000000000000000000002006400000000000000000000000000EF0FBB";
    // Captured from the same washer on 2026-10-25 after starting Cotton / Cold /
    // No spin / Normal rinse / Normal soil through rethink. The physical appliance
    // first measured the empty load, then entered Washing with a 39-minute estimate.
    const SAMPLE_MEASURING: &str = "AAFF200A006000D4FA000100EC004E0000010112011200000000000000000000000000010000030064000000000000000000000000000000040112011201000301010100000000002000010100030064000000000000000000000000004B97BB";
    const SAMPLE_WASHING: &str = "AAFF200A006000D50B000100EC004E000004011201120100030101010000000040200001010003006400000000000000000000000000000006002700270100030101010000000040200001040003006400000000000000000000000000C3C0BB";
    // Guarded empty-cycle testing on 2026-10-25. These are the exact transitions
    // around a physical pause, a physical resume and a remote pause made while the
    // appliance still reported Remote Start armed.
    const SAMPLE_PHYSICAL_PAUSE: &str = "AAFF200A006000DFA7000100EC004E000006011201120100030101010000000040200001040003006400000000000000000000000000000002011201120100030101010000000040000001060003006400000400000000000000000000BB64BB";
    const SAMPLE_PHYSICAL_RESUME: &str = "AAFF200A006000DFBE000100EC004E000002011201120100030101010000000040000001060003006400000400000000000000000000000006011201120100030101010000000002200001020003006400000400000000000000000000DA3BBB";
    const SAMPLE_RESUME_DOOR_LOCK: &str = "AAFF200A006000DFC0000100EC004E00000601120112010003010101000000000220000102000300640000040000000000000000000000000601120112010003010101000000004220000102000300640000040000000000000000000009BABB";
    const SAMPLE_REMOTE_PAUSE_ARMED: &str = "AAFF200A006000DFC8000100EC004E000006011101120100030101010000000042200001020003006400000400000000000000000000000002011101120100030101010000000042000001060003006400000400000000000000000000C90CBB";
    // Appliance-to-cloud event markers around the guarded control session. C9
    // coincided with physical resume; C8 appeared in the later power-off sequence.
    // They must not be mistaken for commands that can be sent the other way.
    const EVENT_MARKER_C8: &str = "AA09207200C80058BB";
    const PHYSICAL_RESUME_MARKER: &str = "AA09207200C9005BBB";
    // Immediate appliance responses to the inherited Pause and Start packets. 00
    // accompanied a working armed Pause; FF accompanied every rejected Start/resume.
    const COMMAND_ACCEPTED: &str = "AA0820002400A3BB";
    const COMMAND_REJECTED: &str = "AA08200024FFA0BB";

    fn meta() -> Metadata {
        Metadata::new(MODEL_ID, MODEL_ID, "2.11.207")
    }

    fn make() -> (
        Arc<MockHaConnection>,
        Arc<MockThinq2Device>,
        Arc<dyn DeviceHandler>,
    ) {
        let ha = MockHaConnection::new();
        let thinq = MockThinq2Device::new(DEVICE_ID, meta());
        let dev = create(ha.clone(), thinq.clone(), meta());
        (ha, thinq, dev)
    }

    fn prop(ha: &MockHaConnection, name: &str) -> Option<String> {
        ha.device(DEVICE_ID)?
            .properties
            .get(name)
            .map(|p| p.as_string())
    }

    fn expect(ha: &MockHaConnection, name: &str, value: &str) {
        assert_eq!(prop(ha, name).as_deref(), Some(value), "{name}");
    }

    fn emit(thinq: &MockThinq2Device, frame: &str) {
        thinq.emit_data(&hex_decode(frame));
    }

    fn last_packet(thinq: &MockThinq2Device) -> String {
        hex_encode(thinq.outbox().last().unwrap())
    }

    #[test]
    fn exposes_validated_core_controls_and_withholds_unconfirmed_controls() {
        let (ha, _, _) = make();
        let components = ha.device(DEVICE_ID).unwrap().config.unwrap().components;

        for key in [
            "power",
            "set_course",
            "set_temp",
            "set_spin",
            "set_rinse",
            "set_soil",
            "run_programme",
        ] {
            let topic = components[key]["command_topic"].as_str();
            assert!(
                topic.is_some_and(|t| !t.is_empty()),
                "{key} has a command topic"
            );
        }

        for (key, platform) in [
            ("start", "button"),
            ("pause", "button"),
            ("set_delay_end", "number"),
            ("set_steam", "switch"),
            ("set_prewash", "switch"),
            ("set_turbowash", "switch"),
            ("set_crease_care", "switch"),
            ("set_steam_softener", "switch"),
            ("set_medic_rinse", "switch"),
        ] {
            let keys: Vec<&String> = components[key].as_object().unwrap().keys().collect();
            assert_eq!(keys, ["platform"], "{key} is a removal tombstone only");
            assert_eq!(components[key]["platform"], platform, "{key}");
        }
    }

    #[test]
    fn real_powered_on_idle_frame_matches_the_physical_panel() {
        let (ha, thinq, _) = make();
        emit(&thinq, SAMPLE_IDLE);

        expect(&ha, "power", "ON");
        expect(&ha, "status", "Standby");
        expect(&ha, "course", "Not selected");
        expect(&ha, "temp", "Not selected");
        expect(&ha, "spin", "Not selected");
        expect(&ha, "cycles", "2");
        expect(&ha, "remaining_time", "0");
        expect(&ha, "error", "OFF");
        expect(&ha, "error_message", "OK");
        // This protocol uses the inverted lock convention: ON means unlocked.
        expect(&ha, "door_lock", "ON");
        expect(&ha, "child_lock", "ON");
        expect(&ha, "remote_start", "OFF");
    }

    #[test]
    fn real_empty_cycle_frames_decode_detecting_then_washing_with_the_selected_programme() {
        let (ha, thinq, _) = make();

        emit(&thinq, SAMPLE_MEASURING);
        expect(&ha, "power", "ON");
        expect(&ha, "status", "Detecting");
        expect(&ha, "course", "Cotton");
        expect(&ha, "temp", "Cold");
        expect(&ha, "spin", "No spin");
        expect(&ha, "rinse", "Normal");
        expect(&ha, "soil", "Normal");

        emit(&thinq, SAMPLE_WASHING);
        expect(&ha, "status", "Washing");
        expect(&ha, "initial_time", "39");
        expect(&ha, "remaining_time", "39");
        expect(&ha, "error_message", "OK");
    }

    #[test]
    fn real_physical_pause_and_resume_frames_preserve_the_arming_and_lock_transitions() {
        let (ha, thinq, _) = make();

        emit(&thinq, SAMPLE_PHYSICAL_PAUSE);
        expect(&ha, "status", "Paused");
        expect(&ha, "remaining_time", "78");
        expect(&ha, "remote_start", "OFF");

        emit(&thinq, SAMPLE_PHYSICAL_RESUME);
        expect(&ha, "status", "Washing");
        expect(&ha, "remote_start", "ON");
        expect(&ha, "door_lock", "ON"); // transiently unlocked

        emit(&thinq, SAMPLE_RESUME_DOOR_LOCK);
        expect(&ha, "status", "Washing");
        expect(&ha, "remote_start", "ON");
        expect(&ha, "door_lock", "OFF"); // locked once motion/water resumes
    }

    #[test]
    fn real_armed_remote_pause_transitions_to_paused_while_remote_start_remains_armed() {
        let (ha, thinq, _) = make();
        emit(&thinq, SAMPLE_REMOTE_PAUSE_ARMED);

        expect(&ha, "status", "Paused");
        expect(&ha, "remaining_time", "77");
        expect(&ha, "remote_start", "ON");
        expect(&ha, "door_lock", "OFF");
    }

    #[test]
    fn physical_action_markers_are_acknowledged_but_do_not_change_decoded_state() {
        let (ha, thinq, _) = make();
        emit(&thinq, SAMPLE_WASHING);
        let before = ha.device(DEVICE_ID).unwrap().properties;
        thinq.reset_recorder();

        emit(&thinq, EVENT_MARKER_C8);
        emit(&thinq, PHYSICAL_RESUME_MARKER);
        assert_eq!(ha.device(DEVICE_ID).unwrap().properties, before);
        let acks: Vec<String> = thinq
            .sent()
            .into_iter()
            .filter(|m| m.cmd == "ack")
            .map(|m| m.data.as_str().unwrap_or("").to_string())
            .collect();
        assert_eq!(acks, ["AA08F00072044DBB", "AA08F00072044DBB"]);
    }

    #[test]
    fn observed_command_response_records_do_not_mutate_appliance_properties() {
        let (ha, thinq, _) = make();
        emit(&thinq, SAMPLE_WASHING);
        let before = ha.device(DEVICE_ID).unwrap().properties;

        emit(&thinq, COMMAND_ACCEPTED);
        emit(&thinq, COMMAND_REJECTED);
        assert_eq!(ha.device(DEVICE_ID).unwrap().properties, before);
    }

    #[test]
    fn encodes_the_commands_accepted_by_the_real_appliance() {
        let (_, thinq, dev) = make();

        dev.set_property("power", "ON");
        assert_eq!(last_packet(&thinq), "AA08F02A010098BB");

        dev.set_property("set_course", "Cotton");
        dev.set_property("set_soil", "Normal");
        dev.set_property("set_spin", "No spin");
        dev.set_property("set_temp", "Cold");
        dev.set_property("set_rinse", "Normal");
        dev.set_property("run_programme", "");
        assert_eq!(
            last_packet(&thinq),
            "AA16F02601030101010000000000030000000000B5BB"
        );

        dev.set_property("power", "OFF");
        assert_eq!(last_packet(&thinq), "AA09F0240101009CBB");
    }

    #[test]
    fn withheld_controls_ignore_their_commands() {
        let (ha, thinq, dev) = make();
        let before = ha.device(DEVICE_ID).unwrap().properties;
        for (key, value) in [
            ("start", ""),
            ("start", "F024050100"),
            ("pause", ""),
            ("set_delay_end", "5"),
            ("set_steam", "ON"),
            ("set_prewash", "ON"),
            ("set_turbowash", "ON"),
            ("set_crease_care", "ON"),
            ("set_steam_softener", "ON"),
            ("set_medic_rinse", "ON"),
        ] {
            dev.set_property(key, value);
        }
        assert!(thinq.outbox().is_empty());
        assert_eq!(ha.device(DEVICE_ID).unwrap().properties, before);

        dev.set_property("set_course", "Cotton");
        dev.set_property("set_soil", "Normal");
        dev.set_property("set_spin", "No spin");
        dev.set_property("set_temp", "Cold");
        dev.set_property("set_rinse", "Normal");
        dev.set_property("run_programme", "");
        // Neither the delay nor the option bits reach the programme frame.
        assert_eq!(
            last_packet(&thinq),
            "AA16F02601030101010000000000030000000000B5BB"
        );
    }

    #[test]
    fn registry_resolves() {
        assert!(crate::registry::t2_factory(MODEL_ID).is_some());
    }

    // Captured from an F4WR7009SYW during Allergy Care at 60 °C / 800 rpm (upstream PR #397).
    const F4_DETECTING: &str = "AAFF200A0039002756000100EB0027000004022802282D0003050601000000804220000101002B006400000000000000000000000000DE62BB";
    const F4_WASHING: &str = "AAFF200A003900275F000100EB0027000006021C021C2D0003050601000000804200000104002B006400000000000000000000000000DE49BB";
    const F4_RINSING: &str = "AAFF200A0039003211000100EB00270000070036021C2D0003050001000000004200000606002B00640000000005EB000000000000007037BB";
    const F4_SPINNING: &str = "AAFF200A00390035DC000100EB0027000008000A021C2D0000050000000000004200000607002B0064000003000635000000000000005DC4BB";
    const F4_POSSIBLE_CYCLE_SUMMARY: &str = "AAFF200A003900368300010AE20027000004022802282D0003050601000000800220000601002B006400000000064100000000000000F154BB";
    const F4_END_LOCKED: &str = "AAFF200A0039003685000100EB002700000A0000021C2D0000000000000000004000000608002B0064000003000641000000000000006885BB";
    const F4_END_UNLOCKED: &str = "AAFF200A0039003686000100EB002700000A0000021C2D0000000000000000000000000608002B00640000030006410000000000000054F5BB";
    const F4_FACTORY_DOWNLOAD_SELECTED: &str = "AAFF200A006000264E000100EC004E000001022602262D0003020601000000800000000400002B006400000500000000000000000000000001001300130E00030A0001000000000000000100642B0064000001000000000000000000006CC1BB";
    const F4_FACTORY_DOWNLOAD_STORED: &str = "AAFF200A003900262E000100EB002700000103050305040003010401000000000000000200002B00640000020000000000000000000086B8BB";

    #[test]
    fn f4wr7009syw_decodes_allergy_care_and_stored_download_preset() {
        let (ha, thinq, _) = make();

        emit(&thinq, F4_DETECTING);
        expect(&ha, "status", "Detecting");
        expect(&ha, "remaining_time", "160");
        expect(&ha, "temp", "60 °C");
        expect(&ha, "spin", "800 rpm");
        expect(&ha, "door_lock", "OFF");

        emit(&thinq, F4_WASHING);
        expect(&ha, "status", "Washing");
        expect(&ha, "remaining_time", "148");
        expect(&ha, "initial_time", "148");

        emit(&thinq, F4_RINSING);
        expect(&ha, "status", "Rinsing");
        expect(&ha, "remaining_time", "54");
        expect(&ha, "energy", "1515");
        expect(&ha, "door_lock", "OFF");

        emit(&thinq, F4_SPINNING);
        expect(&ha, "status", "Spinning");
        expect(&ha, "remaining_time", "10");
        expect(&ha, "energy", "1589");

        emit(&thinq, F4_POSSIBLE_CYCLE_SUMMARY);
        expect(&ha, "status", "Spinning");
        expect(&ha, "energy", "1589");

        emit(&thinq, F4_END_LOCKED);
        expect(&ha, "status", "End");
        expect(&ha, "remaining_time", "0");
        expect(&ha, "energy", "1601");
        expect(&ha, "door_lock", "OFF");

        emit(&thinq, F4_END_UNLOCKED);
        expect(&ha, "status", "End");
        expect(&ha, "energy", "1601");
        expect(&ha, "door_lock", "ON");

        emit(&thinq, F4_FACTORY_DOWNLOAD_SELECTED);
        expect(&ha, "status", "Standby");
        expect(&ha, "course", "Rinse + Spin");
        expect(&ha, "smart_course", "Rinse + Spin");
        expect(&ha, "temp", "Not selected");
        expect(&ha, "spin", "1400 rpm");

        emit(&thinq, F4_FACTORY_DOWNLOAD_STORED);
        expect(&ha, "course", "Eco 40-60");
        expect(&ha, "smart_course", "None");
        expect(&ha, "stored_downloaded_course", "Rinse + Spin");
    }

    #[test]
    fn stages_download_preset_and_sends_captured_f025_slot_write() {
        let (ha, thinq, dev) = make();
        for (name, packet) in [
            ("Small Load", "AA18F02503150C03020201000000000100004900000018BB"),
            ("Drain", "AA18F025031517000100000000000000000079000000D5BB"),
            (
                "Sleeve Hems and Collars",
                "AA18F02503150103070601000000004000006B000000F9BB",
            ),
            ("Baby Care", "AA18F025031501030706020000000050000047000000CCBB"),
            (
                "Small Load (30 °C)",
                "AA18F02503150C0302030100000000010000490000001BBB",
            ),
        ] {
            let before = thinq.outbox().len();
            dev.set_property("set_download_preset", name);
            expect(&ha, "set_download_preset", name);
            assert_eq!(thinq.outbox().len(), before);
            dev.set_property("download_preset", "");
            assert_eq!(thinq.outbox().len(), before + 1);
            assert_eq!(hex_encode(&thinq.outbox()[before]), packet, "{name}");
        }
    }
}
