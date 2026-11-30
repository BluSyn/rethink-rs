//! F_C__Y___W.A__QEUK front-load washer (LG F4WV709P1, AABB) — A-generation UK.
//!
//! Class 0x20 status comes as 30-byte records: 0xEB carries one, 0xEC the previous
//! then the current one. 0xE2 end-of-cycle alerts are ignored. Door lock comes from
//! 0xD8 before status arrives or while Off, from `rec[17] & 0x40` in Standby, and is
//! locked otherwise. Staged `set_*` settings are sent together by `run_programme` as
//! an 18-byte `F0 26` frame. Port of upstream PR #136 + PR #357.

use crate::device_trait::DeviceHandler;
use crate::devices::washer_ctrl::{pub_error_status, pub_temp_spin, set_power_start_pause};
use crate::washer_common::{
    course_code, course_name, fy_base_components, fy_refresh_name, install_components, rinse_name,
    soil_level, COURSE_OPTIONS, FY_REFRESH, RINSE_LABELS, SOIL_LABELS,
};
use rethink_core::device_base::{default_config, process_common_status, AabbDeviceCore};
use rethink_core::{HaConnection, Metadata, Thinq2Device};
use rethink_util::sync::Mutex;
use serde_json::json;
use std::sync::Arc;

const RECORD_LEN: usize = 30;
const DEFAULT_SOIL: u8 = 3;
const DEFAULT_RINSE: u8 = 1;

const OPT_PREWASH: u8 = 0x40;
const OPT_STEAM: u8 = 0x80;
const FLAG_WRINKLE_CARE: u8 = 0x20;

const SET_SPINS: &[(u8, &str)] = &[
    (0, "Not selected"),
    (1, "No spin"),
    (2, "400 rpm"),
    (5, "800 rpm"),
    (7, "1000 rpm"),
    (9, "1200 rpm"),
    (10, "1400 rpm"),
];
const SET_TEMPERATURES: &[(u8, &str)] = &[
    (0, "Not selected"),
    (1, "Cold"),
    (2, "20 °C"),
    (3, "30 °C"),
    (4, "40 °C"),
    (6, "60 °C"),
    (7, "95 °C"),
];
const SET_SOIL_LEVELS: &[(u8, &str)] = &[(0, "Not selected"), (3, "Normal"), (4, "Intensive")];
const SET_RINSES: &[(u8, &str)] = &[(0, "Not selected"), (1, "Normal"), (2, "Rinse+")];

fn lookup_label(table: &[(u8, &'static str)], code: u8) -> &'static str {
    table
        .iter()
        .find(|(c, _)| *c == code)
        .map_or("None", |(_, l)| *l)
}

fn lookup_code(table: &[(u8, &str)], label: &str) -> Option<u8> {
    table
        .iter()
        .find(|(_, l)| *l == label)
        .map(|(c, _)| *c)
}

fn table_options(table: &[(u8, &'static str)]) -> Vec<&'static str> {
    table.iter().map(|(_, l)| *l).collect()
}

#[derive(Clone, Copy, Default)]
struct Reported {
    course: u8,
    soil: u8,
    spin: u8,
    temp: u8,
    rinse: u8,
    options: u8,
    flags: u8,
}

#[derive(Clone, Copy, Default)]
struct Pending {
    course: Option<u8>,
    soil: Option<u8>,
    spin: Option<u8>,
    temp: Option<u8>,
    rinse: Option<u8>,
    prewash: Option<bool>,
    steam: Option<bool>,
    wrinkle_care: Option<bool>,
}

struct State {
    last_status: i32,
    reported: Reported,
    pending: Pending,
}

impl State {
    fn new() -> Self {
        Self {
            last_status: -1,
            reported: Reported::default(),
            pending: Pending::default(),
        }
    }

    fn effective_course(&self) -> u8 {
        self.pending.course.unwrap_or(self.reported.course)
    }
    fn effective_soil(&self) -> u8 {
        self.pending.soil.unwrap_or(self.reported.soil)
    }
    fn effective_spin(&self) -> u8 {
        self.pending.spin.unwrap_or(self.reported.spin)
    }
    fn effective_temp(&self) -> u8 {
        self.pending.temp.unwrap_or(self.reported.temp)
    }
    fn effective_rinse(&self) -> u8 {
        self.pending.rinse.unwrap_or(self.reported.rinse)
    }
    fn effective_prewash(&self) -> bool {
        self.pending
            .prewash
            .unwrap_or(self.reported.options & OPT_PREWASH != 0)
    }
    fn effective_steam(&self) -> bool {
        self.pending
            .steam
            .unwrap_or(self.reported.options & OPT_STEAM != 0)
    }
    fn effective_wrinkle_care(&self) -> bool {
        self.pending
            .wrinkle_care
            .unwrap_or(self.reported.flags & FLAG_WRINKLE_CARE != 0)
    }

    fn programme_command(&self) -> Option<[u8; 18]> {
        let course = self.effective_course();
        let spin = self.effective_spin();
        let temp = self.effective_temp();
        if course == 0 || spin == 0 || temp == 0 {
            return None;
        }
        let soil = match self.effective_soil() {
            0 => DEFAULT_SOIL,
            v => v,
        };
        let rinse = match self.effective_rinse() {
            0 => DEFAULT_RINSE,
            v => v,
        };
        let mut options = 0u8;
        if self.effective_prewash() {
            options |= OPT_PREWASH;
        }
        if self.effective_steam() {
            options |= OPT_STEAM;
        }
        let mut flags = 0x03u8; // initialBit | remoteStart
        if self.effective_wrinkle_care() {
            flags |= FLAG_WRINKLE_CARE;
        }
        Some([
            0xf0, 0x26, course, soil, spin, temp, rinse, 0, 0, 0, 0, options, flags, 0, 0, 0, 0, 0,
        ])
    }
}

pub struct Device {
    core: Arc<AabbDeviceCore>,
    state: Mutex<State>,
}

impl Device {
    pub fn new(ha: Arc<dyn HaConnection>, thinq: Arc<dyn Thinq2Device>, meta: Metadata) -> Arc<Self> {
        let core = AabbDeviceCore::with_auto_ack(ha, thinq.clone(), true);
        let this = Arc::new(Self {
            core: core.clone(),
            state: Mutex::new(State::new()),
        });

        let mut base = default_config(&meta, Some(json!({"name": "LG Washer"})));
        install_components(&mut base, fy_base_components(FY_REFRESH));
        let course_opts: Vec<&str> = COURSE_OPTIONS.iter().map(|(_, l)| *l).collect();
        install_components(
            &mut base,
            [
                ("set_course", json!({"platform":"select","unique_id":"$deviceid-set_course","state_topic":"$this/set_course","command_topic":"$this/set_course/set","name":"Set course","icon":"mdi:tune-vertical","options":course_opts})),
                ("set_temp", json!({"platform":"select","unique_id":"$deviceid-set_temp","state_topic":"$this/set_temp","command_topic":"$this/set_temp/set","name":"Set temperature","icon":"mdi:thermometer","options":table_options(SET_TEMPERATURES)})),
                ("set_spin", json!({"platform":"select","unique_id":"$deviceid-set_spin","state_topic":"$this/set_spin","command_topic":"$this/set_spin/set","name":"Set spin","icon":"mdi:autorenew","options":table_options(SET_SPINS)})),
                ("set_rinse", json!({"platform":"select","unique_id":"$deviceid-set_rinse","state_topic":"$this/set_rinse","command_topic":"$this/set_rinse/set","name":"Set rinse","icon":"mdi:water","options":table_options(SET_RINSES)})),
                ("set_soil", json!({"platform":"select","unique_id":"$deviceid-set_soil","state_topic":"$this/set_soil","command_topic":"$this/set_soil/set","name":"Set soil level","icon":"mdi:washing-machine","options":table_options(SET_SOIL_LEVELS)})),
                ("set_steam", json!({"platform":"switch","unique_id":"$deviceid-set_steam","state_topic":"$this/set_steam","command_topic":"$this/set_steam/set","name":"Set steam","icon":"mdi:kettle-steam"})),
                ("set_prewash", json!({"platform":"switch","unique_id":"$deviceid-set_prewash","state_topic":"$this/set_prewash","command_topic":"$this/set_prewash/set","name":"Set pre-wash","icon":"mdi:water-sync"})),
                ("set_wrinkle_care", json!({"platform":"switch","unique_id":"$deviceid-set_wrinkle_care","state_topic":"$this/set_wrinkle_care","command_topic":"$this/set_wrinkle_care/set","name":"Set wrinkle care","icon":"mdi:tshirt-crew-outline"})),
                ("run_programme", json!({"platform":"button","unique_id":"$deviceid-run_programme","command_topic":"$this/run_programme/set","payload_press":"","name":"Run programme","icon":"mdi:play-box-outline"})),
                ("steam", json!({"platform":"binary_sensor","unique_id":"$deviceid-steam","state_topic":"$this/steam","name":"Steam","icon":"mdi:kettle-steam"})),
                ("wrinkle_care", json!({"platform":"binary_sensor","unique_id":"$deviceid-wrinkle_care","state_topic":"$this/wrinkle_care","name":"Wrinkle care","icon":"mdi:tshirt-crew-outline"})),
                ("prewash", json!({"platform":"binary_sensor","unique_id":"$deviceid-prewash","state_topic":"$this/prewash","name":"Pre-wash","icon":"mdi:water-sync"})),
                ("soil", json!({"platform":"sensor","unique_id":"$deviceid-soil","state_topic":"$this/soil","name":"Soil level","icon":"mdi:washing-machine","device_class":"enum","options":SOIL_LABELS})),
                ("rinse", json!({"platform":"sensor","unique_id":"$deviceid-rinse","state_topic":"$this/rinse","name":"Rinse","icon":"mdi:water","device_class":"enum","options":RINSE_LABELS})),
                ("child_lock", json!({"platform":"binary_sensor","unique_id":"$deviceid-child_lock","state_topic":"$this/child_lock","name":"Child lock","icon":"mdi:account-lock","device_class":"lock","entity_category":"diagnostic"})),
                ("active", json!({"platform":"binary_sensor","unique_id":"$deviceid-active","state_topic":"$this/active","name":"Active","icon":"mdi:washing-machine"})),
                ("sleep", json!({"platform":"binary_sensor","unique_id":"$deviceid-sleep","state_topic":"$this/sleep","name":"Sleep","icon":"mdi:sleep"})),
                ("tub_clean_count", json!({"platform":"sensor","unique_id":"$deviceid-tub_clean_count","state_topic":"$this/tub_clean_count","name":"Washes since drum clean","icon":"mdi:washing-machine-alert","entity_category":"diagnostic"})),
                ("delay_remaining", json!({"platform":"sensor","unique_id":"$deviceid-delay_remaining","state_topic":"$this/delay_remaining","device_class":"duration","unit_of_measurement":"min","name":"Delay remaining","icon":"mdi:clock-start"})),
                // Withdrawn in favour of upstream's entities (tub_clean is now tub_clean_count)
                ("pre_state", json!({"platform":"sensor"})),
                ("tub_clean", json!({"platform":"sensor"})),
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
        let is_e2 = buf.len() == 32 && buf[0] == 0x20 && buf[1] == 0xe2;
        let is_d8 = buf.len() == 3 && buf[0] == 0x20 && buf[1] == 0xd8;
        if is_e2 {
            return;
        }
        if is_d8 {
            // Only used before a status record arrives or while Off. In Standby rec[17] bit 6
            // is authoritative, and during a cycle 0xD8 can fire spuriously.
            if self.state.lock().last_status <= 0 {
                // HA lock: OFF=Locked, ON=Unlocked
                self.core.publish_on_off("door_lock", buf[2] == 0);
            }
            return;
        }
        if let Some(rec) = process_common_status(buf, 0x20, RECORD_LEN) {
            self.process_record(rec);
        }
    }

    fn publish_settings(&self, s: &State) {
        self.core.publish_property(
            "set_course",
            course_name(u32::from(s.effective_course()))
                .unwrap_or("None")
                .into(),
        );
        self.core
            .publish_property("set_temp", lookup_label(SET_TEMPERATURES, s.effective_temp()).into());
        self.core
            .publish_property("set_spin", lookup_label(SET_SPINS, s.effective_spin()).into());
        self.core
            .publish_property("set_rinse", lookup_label(SET_RINSES, s.effective_rinse()).into());
        self.core
            .publish_property("set_soil", lookup_label(SET_SOIL_LEVELS, s.effective_soil()).into());
        self.core.publish_on_off("set_prewash", s.effective_prewash());
        self.core.publish_on_off("set_steam", s.effective_steam());
        self.core
            .publish_on_off("set_wrinkle_care", s.effective_wrinkle_care());
    }

    fn process_record(&self, rec: &[u8]) {
        let status = rec[2];
        let remain_h = rec[3];
        let remain_m = rec[4];
        let initial_h = rec[5];
        let initial_m = rec[6];
        let course = rec[7];
        let error_code = rec[8];
        let soil = rec[9];
        let spin = rec[10];
        let temp = rec[11];
        let rinse = rec[12];
        let delay_h = rec[14];
        let delay_m = rec[15];
        let options = rec[16];
        let flags = rec[17];
        let tub_clean_count = rec[23];
        let sleep = rec[29] & 0x01 != 0;

        let steam = options & OPT_STEAM != 0;
        let prewash = options & OPT_PREWASH != 0;
        let remote_start = flags & 0x02 != 0;
        let wrinkle_care = flags & FLAG_WRINKLE_CARE != 0;
        let active = flags & 0x40 != 0;
        let child_lock = flags & 0x80 != 0;

        self.core.publish_on_off("power", status > 0);
        pub_error_status(&self.core, error_code, status, fy_refresh_name);
        self.core.publish_property(
            "course",
            course_name(u32::from(course)).unwrap_or("None").into(),
        );
        pub_temp_spin(&self.core, temp, spin);
        self.core.publish_property(
            "remaining_time",
            (remain_h as i64 * 60 + remain_m as i64).into(),
        );
        self.core.publish_property(
            "initial_time",
            (initial_h as i64 * 60 + initial_m as i64).into(),
        );
        self.core.publish_property(
            "delay_remaining",
            (delay_h as i64 * 60 + delay_m as i64).into(),
        );
        self.core.publish_on_off("remote_start", remote_start);
        self.core.publish_on_off("steam", steam);
        self.core.publish_on_off("wrinkle_care", wrinkle_care);
        self.core.publish_on_off("prewash", prewash);
        self.core
            .publish_property("soil", soil_level(usize::from(soil)).unwrap_or("None").into());
        self.core
            .publish_property("rinse", rinse_name(usize::from(rinse)).unwrap_or("None").into());
        self.core.publish_on_off("active", active);
        // HA lock: OFF=Locked, ON=Unlocked
        self.core.publish_on_off("child_lock", !child_lock);
        self.core
            .publish_property("tub_clean_count", (tub_clean_count as i64).into());
        self.core.publish_on_off("sleep", sleep);

        let snapshot = {
            let mut st = self.state.lock();
            st.last_status = i32::from(status);
            let prev = st.reported;
            let next = Reported {
                course,
                soil,
                spin,
                temp,
                rinse,
                options,
                flags,
            };
            st.reported = next;
            // A change made on the panel replaces what was staged in HA for that setting.
            // Sleep, Off, and waking clear or restore everything, so ignore those transitions.
            if prev.course != 0 && course != 0 && !sleep {
                if prev.course != next.course {
                    st.pending.course = None;
                }
                if prev.soil != next.soil {
                    st.pending.soil = None;
                }
                if prev.spin != next.spin {
                    st.pending.spin = None;
                }
                if prev.temp != next.temp {
                    st.pending.temp = None;
                }
                if prev.rinse != next.rinse {
                    st.pending.rinse = None;
                }
                if (prev.options & OPT_PREWASH != 0) != prewash {
                    st.pending.prewash = None;
                }
                if (prev.options & OPT_STEAM != 0) != steam {
                    st.pending.steam = None;
                }
                if (prev.flags & FLAG_WRINKLE_CARE != 0) != wrinkle_care {
                    st.pending.wrinkle_care = None;
                }
            }
            State {
                last_status: st.last_status,
                reported: st.reported,
                pending: st.pending,
            }
        };
        self.publish_settings(&snapshot);

        // Off -> unlocked (ON); Standby -> rec[17] bit 6; else locked (OFF).
        if status == 0 {
            self.core.publish_property("door_lock", "ON".into());
        } else if status == 1 {
            self.core.publish_on_off("door_lock", !active);
        } else {
            self.core.publish_property("door_lock", "OFF".into());
        }
    }

    pub fn set_property(&self, prop: &str, mqtt_value: &str) {
        if prop == "run_programme" {
            let (cmd, snapshot) = {
                let mut st = self.state.lock();
                let Some(cmd) = st.programme_command() else {
                    return;
                };
                st.pending = Pending::default();
                let snap = State {
                    last_status: st.last_status,
                    reported: st.reported,
                    pending: st.pending,
                };
                (cmd, snap)
            };
            self.core.send(&cmd);
            self.publish_settings(&snapshot);
            return;
        }

        match prop {
            "set_prewash" | "set_steam" | "set_wrinkle_care" => {
                let snapshot = {
                    let mut st = self.state.lock();
                    if mqtt_value == "ON" || mqtt_value == "OFF" {
                        let on = mqtt_value == "ON";
                        match prop {
                            "set_prewash" => st.pending.prewash = Some(on),
                            "set_steam" => st.pending.steam = Some(on),
                            "set_wrinkle_care" => st.pending.wrinkle_care = Some(on),
                            _ => {}
                        }
                    }
                    State {
                        last_status: st.last_status,
                        reported: st.reported,
                        pending: st.pending,
                    }
                };
                self.publish_settings(&snapshot);
                return;
            }
            "set_course" | "set_temp" | "set_spin" | "set_rinse" | "set_soil" => {
                let snapshot = {
                    let mut st = self.state.lock();
                    match prop {
                        "set_course" => {
                            if let Some(c) = course_code(mqtt_value) {
                                st.pending.course = Some(c);
                            }
                        }
                        "set_temp" => {
                            if let Some(c) = lookup_code(SET_TEMPERATURES, mqtt_value) {
                                st.pending.temp = Some(c);
                            }
                        }
                        "set_spin" => {
                            if let Some(c) = lookup_code(SET_SPINS, mqtt_value) {
                                st.pending.spin = Some(c);
                            }
                        }
                        "set_rinse" => {
                            if let Some(c) = lookup_code(SET_RINSES, mqtt_value) {
                                st.pending.rinse = Some(c);
                            }
                        }
                        "set_soil" => {
                            if let Some(c) = lookup_code(SET_SOIL_LEVELS, mqtt_value) {
                                st.pending.soil = Some(c);
                            }
                        }
                        _ => {}
                    }
                    State {
                        last_status: st.last_status,
                        reported: st.reported,
                        pending: st.pending,
                    }
                };
                self.publish_settings(&snapshot);
                return;
            }
            _ => {}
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
    use rethink_core::device_base::wrap_aabb;
    use rethink_core::{hex_decode, hex_encode, MockHaConnection, MockThinq2Device};
    use std::collections::HashMap;

    const DEVICE_ID: &str = "test-id";
    fn meta() -> Metadata {
        Metadata::new("F_C__Y___W.A__QEUK", "F_C__Y___W.A__QEUK", "1.0.0")
    }
    fn make() -> (
        std::sync::Arc<MockHaConnection>,
        std::sync::Arc<MockThinq2Device>,
        std::sync::Arc<Device>,
    ) {
        let ha = MockHaConnection::new();
        let thinq = MockThinq2Device::new(DEVICE_ID, meta());
        let dev = Device::new(ha.clone(), thinq.clone(), meta());
        (ha, thinq, dev)
    }
    fn prop(ha: &MockHaConnection, n: &str) -> Option<String> {
        ha.device(DEVICE_ID)?.properties.get(n).map(|p| p.as_string())
    }
    fn props(ha: &MockHaConnection) -> HashMap<String, rethink_core::PropertyValue> {
        ha.device(DEVICE_ID).unwrap().properties
    }
    fn emit(thinq: &MockThinq2Device, frame: &str) {
        thinq.emit_data(&hex_decode(frame));
    }

    // Real captures from upstream tests; 0xEC carries [previous][current].
    const SAMPLE_WASHING_EC: &str = "AA4220EC001C06012C02010100030A0601000000004000000306000A003400000500001C06012B02010100030A0601000000004000000306000A003400000500FEBB";
    const SAMPLE_STEAM_ON_EC: &str = "AA4220EC001C01033B033B0100030A0401000000000000000301002D003400000400001C01032803280100030A0601000000800000000401002D0034000004002ABB";
    const SAMPLE_WRINKLE_CARE_ON_EC: &str = "AA4220EC001C060126012B0100030A04010000000060000001060024003400000400001C060125012B0100030A04010000000060000001060024003400000400D8BB";
    const SAMPLE_CHILD_LOCK_ON_EC: &str = "AA4220EC001C060109010C0100030A04010000000040000001060023003400000400001C060109010C0100030A040100000000C000000106002300340000040001BB";
    const SAMPLE_READY_1000_EC: &str = "AA4220EC001C01003B003B3200030904010000000100000001010027003400000000001C01011501150700030704010000000000000002010027003400000300B9BB";
    const SAMPLE_REMOTE_START_ON_EC: &str = "AA4220EC001C01033B033B0100030A04010000000000000003010022006400000400001C01033B033B0100030A040100000000020000030100220064000004003BBB";
    const SAMPLE_REMOTE_START_OFF_EC: &str = "AA4220EC001C01033B033B0100030A04010000000042000003010022006400000400001C01033B033B0100030A04010000000040000003010022006400000400BBBB";
    const SAMPLE_REMOTE_START_LOCKED_EC: &str = "AA4220EC001C01033B033B0100030A04010000000002000003010022006400000400001C01033B033B0100030A04010000000042000003010022006400000400E5BB";
    const SAMPLE_REMOTE_START_UNLOCKED_EC: &str = "AA4220EC001C01033B033B0100030A04010000000040000003010022006400000400001C01033B033B0100030A04010000000000000003010022006400000400F9BB";
    const SAMPLE_SLEEP_EC: &str = "AA4220EC001C01033B033B0100030A04010000000042000003010022006400000400001C01033B033B00000000000000000000420000030100220064000004018BBB";
    const SAMPLE_WOKEN_EC: &str = "AA4220EC001C01033B033B0000000000000000000002000003010022006400000401001C010000000000000000000000000000020000000100220064000000009DBB";
    const SAMPLE_QUICK_14_EC: &str = "AA4220EC001C01000000000000000000000000000042000000010022006400000000001C06000A000A0C00030102010000000042000001060022006400000000A3BB";
    const SAMPLE_ECO_EC: &str = "AA4220EC001C01000A000A0000000000000000000042000001010022006400000000001C04020F020F040003070601000000004200000104002200640000000042BB";
    const SAMPLE_EASY_CARE_EC: &str = "AA4220EC001C01020F020F0000000000000000000042000003010022006400000000001C0401220122020003020201000000004200000104002200640000000015BB";
    const SAMPLE_WRINKLE_CARE_READY_EC: &str = "AA4220EC001C01041E041E0100030A04010000000022000003010023006400000400001C01041E041E0100030A04010000000062000003010023006400000400D7BB";
    const SAMPLE_PREWASH_READY_EC: &str = "AA4220EC001C01041004100100030A04010000004002000003010023006400000500001C01041004100100030A04010000004042000003010023006400000500D9BB";
    const SAMPLE_EXTRA_RINSE_READY_EC: &str = "AA4220EC001C01040C040C0100030A04020000000002000003010023006400000500001C01040C040C0100030A04020000000042000003010023006400000500ABBB";
    const SAMPLE_INTENSIVE_READY_EC: &str = "AA4220EC001C01032103210100040A04010000000002000003010023006400000400001C01032103210100040A0401000000004200000301002300640000040019BB";
    const SAMPLE_DELAYED_EC: &str = "AA4220EC001C03004800480100000A04010004000000000006030009003400000500001C03004700480100000A040100040000000000060300090034000005009BBB";
    const SAMPLE_SPINNING_EC: &str = "AA4220EC001C08000302010100000A0000000000004000000608000A003400000500001C08000202010100000A0000000000004000000608000A003400000500D6BB";
    const SAMPLE_END_EC: &str = "AA4220EC001C0A0000020101000000000000000000400000060A000A003400000500001C0A0000020101000000000000000000000000060A000A00340000050067BB";
    const SAMPLE_OFF_EC: &str = "AA4220EC001C000000020101000000000000000000000000030A000A003400000500001C0000000201010000000000000000000000000300000A0034000005009BBB";
    const SAMPLE_E2_IGNORED: &str =
        "AA2420E2091C04032603260100030A0601000000400000000604000A003400000500B8BB";
    const SAMPLE_WASHING_EB: &str =
        "AA2420EB001C06003200480100000A0601000000000000000606000A003400000500C4BB";
    const SAMPLE_DOOR_UNLOCKED: &str = "AA0720D800FCBB";
    const SAMPLE_DOOR_LOCKED: &str = "AA0720D80BE1BB";
    const SAMPLE_DOOR_LOCKED_30: &str = "AA0720D8308CBB";
    const SAMPLE_ERROR_EC: &str = "AA4220EC001C04031503150100030A06010007000000000001040032003400000400001C12031503150101030A060100070000000000041200320034000004009BBB";

    const WRITE_INIT: &str = "AA0EF0ED1121010000001800B5BB";
    const WRITE_POWER_ON: &str = "AA08F02A010098BB";
    const WRITE_POWER_OFF: &str = "AA09F0240101009CBB";
    const WRITE_PAUSE: &str = "AA09F02404010099BB";
    const WRITE_START: &str = "AA09F02405010098BB";
    const WRITE_RUN_QUICK_14: &str = "AA16F0260C030102010000000000030000000000B9BB";
    const WRITE_RUN_ECO: &str = "AA16F02604030706010000000000030000000000BBBB";
    const WRITE_APP_WRINKLE_CARE: &str = "AA16F02601030A0401000000000023000000000059BB";
    const WRITE_APP_PREWASH: &str = "AA16F02601030A0401000000004003000000000079BB";
    const WRITE_APP_EXTRA_RINSE: &str = "AA16F02601030A04020000000000030000000000B8BB";
    const WRITE_APP_INTENSIVE: &str = "AA16F02601040A04010000000000030000000000B8BB";

    #[test]
    fn config_exposes_expected_components() {
        let (ha, _, _) = make();
        let devinfo = ha.device(DEVICE_ID).unwrap();
        let comps = &devinfo.config.as_ref().unwrap().components;
        for c in [
            "power",
            "start",
            "pause",
            "set_course",
            "set_temp",
            "set_spin",
            "set_rinse",
            "set_soil",
            "set_steam",
            "set_prewash",
            "set_wrinkle_care",
            "run_programme",
            "status",
            "error",
            "error_message",
            "course",
            "temp",
            "spin",
            "remote_start",
            "door_lock",
            "steam",
            "wrinkle_care",
            "prewash",
            "soil",
            "rinse",
            "child_lock",
            "active",
            "sleep",
            "tub_clean_count",
            "initial_time",
            "remaining_time",
            "delay_remaining",
        ] {
            assert!(comps.contains_key(c), "component {c} present");
        }
        assert_eq!(comps.len(), 32 + 2);
        assert_eq!(comps["pre_state"], json!({"platform": "sensor"}));
        assert_eq!(comps["tub_clean"], json!({"platform": "sensor"}));
    }

    #[test]
    fn delayed_washing_spinning_and_end_decode_properly() {
        let (ha, thinq, _) = make();
        emit(&thinq, SAMPLE_DELAYED_EC);
        assert_eq!(prop(&ha, "power").as_deref(), Some("ON"));
        assert_eq!(prop(&ha, "status").as_deref(), Some("Delayed"));
        assert_eq!(prop(&ha, "course").as_deref(), Some("Cotton"));
        assert_eq!(prop(&ha, "spin").as_deref(), Some("1400 rpm"));
        assert_eq!(prop(&ha, "temp").as_deref(), Some("40 °C"));
        assert_eq!(prop(&ha, "remaining_time").as_deref(), Some("71"));
        assert_eq!(prop(&ha, "initial_time").as_deref(), Some("72"));
        assert_eq!(prop(&ha, "delay_remaining").as_deref(), Some("240"));
        assert_eq!(prop(&ha, "door_lock").as_deref(), Some("OFF"));
        assert_eq!(prop(&ha, "tub_clean_count").as_deref(), Some("9"));

        emit(&thinq, SAMPLE_WASHING_EC);
        assert_eq!(prop(&ha, "status").as_deref(), Some("Washing"));
        assert_eq!(prop(&ha, "remaining_time").as_deref(), Some("103"));
        assert_eq!(prop(&ha, "initial_time").as_deref(), Some("121"));
        assert_eq!(prop(&ha, "active").as_deref(), Some("ON"));
        assert_eq!(prop(&ha, "child_lock").as_deref(), Some("ON"));
        assert_eq!(prop(&ha, "tub_clean_count").as_deref(), Some("10"));

        emit(&thinq, SAMPLE_SPINNING_EC);
        assert_eq!(prop(&ha, "status").as_deref(), Some("Spinning"));
        assert_eq!(prop(&ha, "remaining_time").as_deref(), Some("2"));

        emit(&thinq, SAMPLE_END_EC);
        assert_eq!(prop(&ha, "status").as_deref(), Some("End"));
        assert_eq!(prop(&ha, "power").as_deref(), Some("ON"));
        assert_eq!(prop(&ha, "spin").as_deref(), Some("Not selected"));
        assert_eq!(prop(&ha, "temp").as_deref(), Some("Not selected"));
        assert_eq!(prop(&ha, "course").as_deref(), Some("Cotton"));
        assert_eq!(prop(&ha, "door_lock").as_deref(), Some("OFF"));

        emit(&thinq, SAMPLE_OFF_EC);
        assert_eq!(prop(&ha, "power").as_deref(), Some("OFF"));
        assert_eq!(prop(&ha, "status").as_deref(), Some("Off"));
        assert_eq!(prop(&ha, "door_lock").as_deref(), Some("ON"));
    }

    #[test]
    fn steam_wrinkle_care_and_child_lock_toggle() {
        let (ha, thinq, _) = make();
        emit(&thinq, SAMPLE_STEAM_ON_EC);
        assert_eq!(prop(&ha, "steam").as_deref(), Some("ON"));
        assert_eq!(prop(&ha, "wrinkle_care").as_deref(), Some("OFF"));
        emit(&thinq, SAMPLE_WRINKLE_CARE_ON_EC);
        assert_eq!(prop(&ha, "steam").as_deref(), Some("OFF"));
        assert_eq!(prop(&ha, "wrinkle_care").as_deref(), Some("ON"));
        emit(&thinq, SAMPLE_CHILD_LOCK_ON_EC);
        assert_eq!(prop(&ha, "child_lock").as_deref(), Some("OFF"));
        emit(&thinq, SAMPLE_WASHING_EC);
        assert_eq!(prop(&ha, "child_lock").as_deref(), Some("ON"));
    }

    #[test]
    fn remote_start_sleep_course_and_standby_door_lock_follow_confirmed_bits() {
        let (ha, thinq, _) = make();
        emit(&thinq, SAMPLE_REMOTE_START_ON_EC);
        assert_eq!(prop(&ha, "remote_start").as_deref(), Some("ON"));
        assert_eq!(prop(&ha, "sleep").as_deref(), Some("OFF"));
        assert_eq!(prop(&ha, "door_lock").as_deref(), Some("ON"));

        emit(&thinq, SAMPLE_REMOTE_START_LOCKED_EC);
        assert_eq!(prop(&ha, "door_lock").as_deref(), Some("OFF"));
        emit(&thinq, SAMPLE_DOOR_UNLOCKED); // 0xD8 ignored in Standby
        assert_eq!(prop(&ha, "door_lock").as_deref(), Some("OFF"));

        emit(&thinq, SAMPLE_REMOTE_START_OFF_EC);
        assert_eq!(prop(&ha, "remote_start").as_deref(), Some("OFF"));
        emit(&thinq, SAMPLE_REMOTE_START_UNLOCKED_EC);
        assert_eq!(prop(&ha, "door_lock").as_deref(), Some("ON"));

        emit(&thinq, SAMPLE_READY_1000_EC);
        assert_eq!(prop(&ha, "remote_start").as_deref(), Some("OFF"));
        assert_eq!(prop(&ha, "course").as_deref(), Some("Mix"));
        assert_eq!(prop(&ha, "spin").as_deref(), Some("1000 rpm"));

        emit(&thinq, SAMPLE_SLEEP_EC);
        assert_eq!(prop(&ha, "sleep").as_deref(), Some("ON"));
        assert_eq!(prop(&ha, "status").as_deref(), Some("Standby"));
        assert_eq!(prop(&ha, "power").as_deref(), Some("ON"));
        emit(&thinq, SAMPLE_WOKEN_EC);
        assert_eq!(prop(&ha, "sleep").as_deref(), Some("OFF"));

        emit(&thinq, SAMPLE_QUICK_14_EC);
        assert_eq!(prop(&ha, "course").as_deref(), Some("Quick 14"));
        assert_eq!(prop(&ha, "spin").as_deref(), Some("No spin"));
        assert_eq!(prop(&ha, "temp").as_deref(), Some("20 °C"));

        emit(&thinq, SAMPLE_ECO_EC);
        assert_eq!(prop(&ha, "course").as_deref(), Some("Eco 40-60"));
        assert_eq!(prop(&ha, "spin").as_deref(), Some("1000 rpm"));
        assert_eq!(prop(&ha, "temp").as_deref(), Some("60 °C"));

        emit(&thinq, SAMPLE_EASY_CARE_EC);
        assert_eq!(prop(&ha, "course").as_deref(), Some("Ease Care"));
        assert_eq!(prop(&ha, "spin").as_deref(), Some("400 rpm"));
        assert_eq!(prop(&ha, "temp").as_deref(), Some("20 °C"));
    }

    #[test]
    fn eb_e2_d8_acks_errors_and_basic_writes() {
        let (ha, thinq, dev) = make();
        emit(&thinq, SAMPLE_DOOR_LOCKED);
        assert_eq!(prop(&ha, "door_lock").as_deref(), Some("OFF"));
        emit(&thinq, SAMPLE_DOOR_UNLOCKED);
        assert_eq!(prop(&ha, "door_lock").as_deref(), Some("ON"));
        emit(&thinq, SAMPLE_DOOR_LOCKED_30);
        assert_eq!(prop(&ha, "door_lock").as_deref(), Some("OFF"));

        emit(&thinq, SAMPLE_WASHING_EB);
        assert_eq!(prop(&ha, "status").as_deref(), Some("Washing"));
        assert_eq!(prop(&ha, "remaining_time").as_deref(), Some("50"));
        let before = props(&ha);
        emit(&thinq, SAMPLE_E2_IGNORED);
        emit(&thinq, "001122");
        emit(&thinq, "AA0820EC010203040506BB");
        assert_eq!(props(&ha), before);

        thinq.reset_recorder();
        emit(&thinq, SAMPLE_DOOR_UNLOCKED);
        emit(&thinq, SAMPLE_E2_IGNORED);
        emit(&thinq, SAMPLE_WASHING_EB);
        emit(&thinq, SAMPLE_WASHING_EC);
        let acks: Vec<String> = thinq
            .sent()
            .into_iter()
            .filter(|m| m.cmd == "ack")
            .map(|m| m.data.as_str().unwrap_or("").to_string())
            .collect();
        assert_eq!(
            acks,
            vec![
                hex_encode(&wrap_aabb(&hex_decode("f000d804"))),
                hex_encode(&wrap_aabb(&hex_decode("f000e204"))),
            ]
        );

        emit(&thinq, SAMPLE_ERROR_EC);
        assert_eq!(prop(&ha, "error").as_deref(), Some("ON"));
        assert_eq!(prop(&ha, "error_message").as_deref(), Some("Door lock error (DE2)"));
        assert_eq!(prop(&ha, "status").as_deref(), Some("Error"));

        thinq.reset_recorder();
        DeviceHandler::start(dev.as_ref());
        dev.set_property("power", "ON");
        dev.set_property("power", "OFF");
        dev.set_property("pause", "");
        dev.set_property("start", "");
        dev.set_property("does-not-exist", "x");
        let sent: Vec<String> = thinq.outbox().iter().map(|b| hex_encode(b)).collect();
        assert_eq!(
            sent,
            vec![WRITE_INIT, WRITE_POWER_ON, WRITE_POWER_OFF, WRITE_PAUSE, WRITE_START]
        );
    }

    #[test]
    fn run_programme_sends_staged_and_panel_options_matching_lg_app() {
        let (ha, thinq, dev) = make();
        emit(&thinq, SAMPLE_REMOTE_START_ON_EC);
        thinq.reset_recorder();
        dev.set_property("set_course", "Quick 14");
        dev.set_property("set_spin", "No spin");
        dev.set_property("set_temp", "20 °C");
        assert!(thinq.outbox().is_empty());
        assert_eq!(prop(&ha, "set_course").as_deref(), Some("Quick 14"));
        dev.set_property("run_programme", "");
        assert_eq!(hex_encode(&thinq.outbox()[0]), WRITE_RUN_QUICK_14);
        assert_eq!(prop(&ha, "set_course").as_deref(), Some("Cotton"));

        // Asleep: nothing sent until course/spin/temp chosen, then uses default soil/rinse.
        let (_ha, thinq, dev) = make();
        emit(&thinq, SAMPLE_SLEEP_EC);
        thinq.reset_recorder();
        dev.set_property("run_programme", "");
        assert!(thinq.outbox().is_empty());
        dev.set_property("set_course", "Eco 40-60");
        dev.set_property("set_spin", "1000 rpm");
        dev.set_property("set_temp", "60 °C");
        dev.set_property("run_programme", "");
        assert_eq!(hex_encode(&thinq.outbox()[0]), WRITE_RUN_ECO);

        // Panel options carried into F0 26, and cleared when overridden in HA.
        let cases = [
            (SAMPLE_WRINKLE_CARE_READY_EC, "set_wrinkle_care", "ON", "OFF", WRITE_APP_WRINKLE_CARE),
            (SAMPLE_PREWASH_READY_EC, "set_prewash", "ON", "OFF", WRITE_APP_PREWASH),
            (SAMPLE_EXTRA_RINSE_READY_EC, "set_rinse", "Rinse+", "Normal", WRITE_APP_EXTRA_RINSE),
            (SAMPLE_INTENSIVE_READY_EC, "set_soil", "Intensive", "Normal", WRITE_APP_INTENSIVE),
        ];
        for (sample, set_prop, on_val, off_val, expected) in cases {
            let (ha, thinq, dev) = make();
            emit(&thinq, sample);
            assert_eq!(prop(&ha, set_prop).as_deref(), Some(on_val));
            thinq.reset_recorder();
            dev.set_property("run_programme", "");
            assert_eq!(hex_encode(&thinq.outbox()[0]), expected);

            // Clearing in HA drops the option regardless of the panel.
            thinq.reset_recorder();
            dev.set_property(set_prop, off_val);
            dev.set_property("run_programme", "");
            let frame = hex_encode(&thinq.outbox()[0]);
            assert_eq!(&frame[4..frame.len() - 4], "F02601030A04010000000000030000000000");

            // Staging from sleep reproduces the same LG app frame.
            let (_ha2, thinq2, dev2) = make();
            emit(&thinq2, SAMPLE_SLEEP_EC);
            thinq2.reset_recorder();
            dev2.set_property("set_course", "Cotton");
            dev2.set_property("set_spin", "1400 rpm");
            dev2.set_property("set_temp", "40 °C");
            dev2.set_property(set_prop, on_val);
            dev2.set_property("run_programme", "");
            assert_eq!(hex_encode(&thinq2.outbox()[0]), expected);
        }

        // Steam + prewash combined -> 0xC0.
        let (ha, thinq, dev) = make();
        emit(&thinq, SAMPLE_STEAM_ON_EC);
        assert_eq!(prop(&ha, "set_steam").as_deref(), Some("ON"));
        emit(&thinq, SAMPLE_SLEEP_EC);
        assert_eq!(prop(&ha, "set_steam").as_deref(), Some("OFF"));
        thinq.reset_recorder();
        dev.set_property("set_course", "Cotton");
        dev.set_property("set_spin", "1400 rpm");
        dev.set_property("set_temp", "60 °C");
        dev.set_property("set_steam", "ON");
        dev.set_property("set_prewash", "ON");
        dev.set_property("run_programme", "");
        let frame = hex_encode(&thinq.outbox()[0]);
        assert_eq!(&frame[4..frame.len() - 4], "F02601030A060100000000C0030000000000");
    }

    #[test]
    fn panel_changes_replace_ha_staging_but_sleep_does_not() {
        let (ha, thinq, dev) = make();
        emit(&thinq, SAMPLE_REMOTE_START_ON_EC);
        dev.set_property("set_prewash", "ON");
        dev.set_property("set_spin", "400 rpm");
        emit(&thinq, SAMPLE_REMOTE_START_ON_EC);
        assert_eq!(prop(&ha, "set_prewash").as_deref(), Some("ON"));
        assert_eq!(prop(&ha, "set_spin").as_deref(), Some("400 rpm"));

        emit(&thinq, SAMPLE_INTENSIVE_READY_EC);
        assert_eq!(prop(&ha, "set_soil").as_deref(), Some("Intensive"));
        assert_eq!(prop(&ha, "set_prewash").as_deref(), Some("ON"));
        assert_eq!(prop(&ha, "set_spin").as_deref(), Some("400 rpm"));

        dev.set_property("set_soil", "Normal");
        emit(&thinq, SAMPLE_PREWASH_READY_EC);
        assert_eq!(prop(&ha, "set_prewash").as_deref(), Some("ON"));
        assert_eq!(prop(&ha, "set_soil").as_deref(), Some("Normal"));

        dev.set_property("set_prewash", "OFF");
        emit(&thinq, SAMPLE_SLEEP_EC);
        assert_eq!(prop(&ha, "set_prewash").as_deref(), Some("OFF"));
        assert_eq!(prop(&ha, "set_spin").as_deref(), Some("400 rpm"));
    }

    #[test]
    fn wv5_alias_decodes_the_a_gen_frames_and_registry_resolves() {
        let canonical = crate::t2_factory("F_C__Y___W.A__QEUK").unwrap();
        let alias = crate::t2_factory("F_V7_Y___W.A__QEUK").unwrap();
        assert!(std::ptr::fn_addr_eq(canonical, alias));
        let ha = MockHaConnection::new();
        let alias_meta = Metadata::new("F_V7_Y___W.A__QEUK", "F_V7_Y___W.A__QEUK", "2.9.61");
        let thinq = MockThinq2Device::new(DEVICE_ID, alias_meta.clone());
        let _dev = alias(ha.clone(), thinq.clone(), alias_meta);
        emit(
            &thinq,
            "AA4220EC001C0100000000010000000000000000000000000001002C006400000000001C04023A023A010003090401000000000000000104002C006400000000B3BB",
        );
        assert_eq!(prop(&ha, "status").as_deref(), Some("Detecting"));
        assert_eq!(prop(&ha, "course").as_deref(), Some("Cotton"));
        assert_eq!(prop(&ha, "temp").as_deref(), Some("40 °C"));
        assert_eq!(prop(&ha, "spin").as_deref(), Some("1200 rpm"));
        assert_eq!(prop(&ha, "remaining_time").as_deref(), Some("178"));
        assert_eq!(prop(&ha, "initial_time").as_deref(), Some("178"));
    }
}
