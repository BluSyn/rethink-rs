//! N2V7_Y___W.B2_QEAP — LG WX3-1208W front-load washer.
//!
//! Strictly validated `AA FF 20 0A` extended envelopes holding 72-byte status
//! records (`0xEB` snapshot or `0xEC` previous/current pair, starting with `0x0A`
//! marker). Stages `Quick 14` and `Cotton` programmes with per-course allowed
//! temperature/spin/rinse options and availability-gated `F0 E5` commands
//! (`run_programme`, `pause`, `resume`, `power_off`). Port of upstream PR #381.

use crate::device_trait::DeviceHandler;
use rethink_core::device_base::{
    default_config, process_enveloped_status, unwrap_aabb, AabbDeviceCore,
};
use rethink_core::{hex_decode, HaConnection, Metadata, PropertyValue, Thinq2Device};
use rethink_util::crc16::crc16;
use rethink_util::sync::Mutex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;

const STATUS_REQUEST: &str = "F0ED112101000000180411120000";
const RECORD_LENGTH: usize = 72;
const RECORD_MARKER: u8 = 0x0a;
const SOIL_OFFSET: usize = 1;
const TEMP_OFFSET: usize = 2;
const RINSE_OFFSET: usize = 3;
const SPIN_OFFSET: usize = 4;
const COURSE_OFFSET: usize = 5;
const REMAINING_TIME_OFFSET: usize = 13;
const INITIAL_TIME_OFFSET: usize = 15;
const STATE_OFFSET: usize = 21;
const TUB_CLEAN_COUNT_OFFSET: usize = 28;
const WASH_OPTIONS_OFFSET: usize = 34;
const TURBO_WASH_ON: u8 = 0x20;
const FLAGS_OFFSET: usize = 37;
const DOOR_CLOSED: u8 = 0x01;
const REMOTE_START_ARMED: u8 = 0x10;
const DRUM_LIGHT_ON: u8 = 0x40;
const ADD_GARMENT_AVAILABLE: u8 = 0x80;
const DOOR_LOCK_OFFSET: usize = 38;

const STATE_STANDBY: u8 = 1;
const STATE_PAUSED: u8 = 2;
const STATE_DETECTING: u8 = 3;
const STATE_WASHING: u8 = 11;
const STATE_RINSING: u8 = 12;
const STATE_SPINNING: u8 = 14;

const STATUS: &[(u8, &str)] = &[
    (0, "Off"),
    (1, "Standby"),
    (2, "Paused"),
    (3, "Detecting"),
    (11, "Washing"),
    (12, "Rinsing"),
    (14, "Spinning"),
    (16, "End"),
    (64, "Start ready"),
];

const COURSES: &[(u8, &str)] = &[
    (0x2e, "Cotton"),
    (0x13, "Cotton Eco"),
    (0x72, "AI Wash"),
    (0x1b, "Duvet"),
    (0x2b, "Mixed Fabric"),
    (0x4b, "Quick 14"),
    (0x1d, "Easy Care"),
    (0x5e, "Wool"),
    (0x88, "Microplastic Care"),
    (0x4f, "Sportswear"),
    (0x04, "Allergy Care"),
    (0xff, "Download Cycle"),
];

const TEMPERATURES: &[(u8, &str)] = &[
    (8, "Cold"),
    (1, "20 °C"),
    (2, "30 °C"),
    (3, "40 °C"),
    (5, "60 °C"),
    (6, "95 °C"),
];

const RINSES: &[(u8, &str)] = &[
    (0, "No rinse"),
    (1, "1 rinse"),
    (2, "2 rinses"),
    (3, "3 rinses"),
    (4, "4 rinses"),
];

const SOIL_LEVELS: &[(u8, &str)] = &[(3, "Normal")];

const SPINS: &[(u8, &str)] = &[
    (0, "No spin"),
    (1, "400 rpm"),
    (2, "600 rpm"),
    (4, "800 rpm"),
    (6, "1000 rpm"),
    (8, "1200 rpm"),
    (12, "Drain only"),
];

const WASH_SPINS: &[u8] = &[1, 2, 4, 6, 8];
const WASH_RINSES: &[u8] = &[1, 2, 3, 4];

struct Programme {
    course: u8,
    default_temp: u8,
    default_spin: u8,
    default_rinse: u8,
    temps: &'static [u8],
    spins: &'static [u8],
    rinses: &'static [u8],
    turbo_wash: u8,
}

const PROGRAMMES: &[Programme] = &[
    Programme {
        course: 0x4b, // Quick 14
        default_temp: 1,
        default_spin: 1,
        default_rinse: 2,
        temps: &[1, 2, 3],
        spins: WASH_SPINS,
        rinses: WASH_RINSES,
        turbo_wash: 1,
    },
    Programme {
        course: 0x2e, // Cotton
        default_temp: 3,
        default_spin: 8,
        default_rinse: 2,
        temps: &[8, 1, 2, 3, 5, 6],
        spins: WASH_SPINS,
        rinses: WASH_RINSES,
        turbo_wash: 0,
    },
];

fn find_programme(course: u8) -> Option<&'static Programme> {
    PROGRAMMES.iter().find(|p| p.course == course)
}

fn named(table: &[(u8, &'static str)], code: u8) -> Option<&'static str> {
    table.iter().find(|(c, _)| *c == code).map(|(_, n)| *n)
}

fn code_of(table: &[(u8, &str)], name: &str) -> Option<u8> {
    table.iter().find(|(_, n)| *n == name).map(|(c, _)| *c)
}

fn labels(table: &[(u8, &'static str)]) -> Vec<&'static str> {
    table.iter().map(|(_, n)| *n).collect()
}

fn filtered_labels(table: &[(u8, &'static str)], allowed: &[u8]) -> Vec<&'static str> {
    table
        .iter()
        .filter(|(c, _)| allowed.contains(c))
        .map(|(_, n)| *n)
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct LiveStatus {
    state: u8,
    armed: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Staged {
    course: u8,
    temp: u8,
    spin: u8,
    rinse: u8,
}

#[derive(Default)]
struct State {
    status: Option<LiveStatus>,
    staged: Option<Staged>,
}

impl State {
    fn can_stage(&self) -> bool {
        matches!(
            self.status,
            Some(LiveStatus {
                state: STATE_STANDBY,
                armed: true
            })
        )
    }

    fn command_available(&self, id: &str) -> bool {
        let Some(LiveStatus { state, armed: true }) = self.status else {
            return false;
        };
        match id {
            "run_programme" => self.can_stage() && self.staged.is_some(),
            "pause" => matches!(state, STATE_WASHING | STATE_RINSING),
            "resume" => state == STATE_PAUSED,
            "power_off" => matches!(state, STATE_DETECTING | STATE_WASHING | STATE_SPINNING),
            _ => false,
        }
    }
}

fn programme_command(staged: Staged, prog: &Programme) -> Vec<u8> {
    vec![
        0xf0,
        0xe5,
        0x00,
        0x02,
        0x01,
        0xff,
        9,
        0x0a,
        staged.course,
        0x1e,
        3, // Normal soil
        0x1f,
        staged.temp,
        0x21,
        staged.spin,
        0x20,
        staged.rinse,
        0x34,
        0, // Pre-wash off
        0x35,
        prog.turbo_wash,
        0x7f,
        0,
        0, // No delay
        0x03,
        1, // Start
    ]
}

fn command_availability(id: &str) -> Value {
    json!([
        { "topic": "$this/availability" },
        { "topic": "$rethink/availability" },
        { "topic": format!("$this/{id}-available") },
    ])
}

fn select_component(
    id: &str,
    name: &str,
    icon: &str,
    options: &[&str],
    avail: &str,
) -> Value {
    json!({
        "platform": "select",
        "unique_id": format!("$deviceid-{id}"),
        "state_topic": format!("$this/{id}"),
        "command_topic": format!("$this/{id}/set"),
        "retain": false,
        "name": name,
        "icon": icon,
        "options": options,
        "availability": command_availability(avail),
        "availability_mode": "all",
    })
}

fn button_component(id: &str, name: &str, icon: &str) -> Value {
    json!({
        "platform": "button",
        "unique_id": format!("$deviceid-{id}"),
        "command_topic": format!("$this/{id}/set"),
        "payload_press": "",
        "retain": false,
        "name": name,
        "icon": icon,
        "availability": command_availability(id),
        "availability_mode": "all",
    })
}

fn strict_frame_valid(buf: &[u8]) -> bool {
    let n = buf.len();
    if n < 6 || buf[0] != 0xaa || buf[n - 1] != 0xbb {
        return false;
    }
    if buf[1] == 0xff {
        if n < 9 || usize::from(u16::from_be_bytes([buf[4], buf[5]])) != n {
            return false;
        }
        let expected = u16::from_be_bytes([buf[n - 3], buf[n - 2]]);
        crc16(&buf[..n - 3]) == expected
    } else {
        if usize::from(buf[1]) != n {
            return false;
        }
        let mut sum = 0u8;
        for &b in &buf[..n - 2] {
            sum = sum.wrapping_add(b);
        }
        buf[n - 2] == (sum ^ 0x55)
    }
}

pub struct Device {
    core: Arc<AabbDeviceCore>,
    state: Mutex<State>,
}

impl Device {
    pub fn new(
        ha: Arc<dyn HaConnection>,
        thinq: Arc<dyn Thinq2Device>,
        meta: Metadata,
    ) -> Arc<Self> {
        let core = AabbDeviceCore::with_auto_ack(ha, thinq.clone(), true);
        let stageable_courses: Vec<&str> = COURSES
            .iter()
            .filter(|(c, _)| find_programme(*c).is_some())
            .map(|(_, l)| *l)
            .collect();
        let mut cfg = default_config(&meta, Some(json!({"name": "LG Washer"})));
        cfg.components = HashMap::from([
            ("status".into(), json!({"platform":"sensor","unique_id":"$deviceid-status","state_topic":"$this/status","name":"Status","icon":"mdi:state-machine","device_class":"enum","options":labels(STATUS)})),
            ("course".into(), json!({"platform":"sensor","unique_id":"$deviceid-course","state_topic":"$this/course","name":"Course","icon":"mdi:pin-outline","device_class":"enum","options":labels(COURSES)})),
            ("temp".into(), json!({"platform":"sensor","unique_id":"$deviceid-temp","state_topic":"$this/temp","name":"Temperature","icon":"mdi:thermometer","device_class":"enum","options":labels(TEMPERATURES)})),
            ("spin".into(), json!({"platform":"sensor","unique_id":"$deviceid-spin","state_topic":"$this/spin","name":"Spin","icon":"mdi:autorenew","device_class":"enum","options":labels(SPINS)})),
            ("rinse".into(), json!({"platform":"sensor","unique_id":"$deviceid-rinse","state_topic":"$this/rinse","name":"Rinse","icon":"mdi:water-sync","device_class":"enum","options":labels(RINSES)})),
            ("soil".into(), json!({"platform":"sensor","unique_id":"$deviceid-soil","state_topic":"$this/soil","name":"Soil level","icon":"mdi:liquid-spot","device_class":"enum","options":labels(SOIL_LEVELS)})),
            ("remaining_time".into(), json!({"platform":"sensor","unique_id":"$deviceid-remaining_time","state_topic":"$this/remaining_time","name":"Remaining time","icon":"mdi:timer-outline","device_class":"duration","unit_of_measurement":"min"})),
            ("initial_time".into(), json!({"platform":"sensor","unique_id":"$deviceid-initial_time","state_topic":"$this/initial_time","name":"Initial time","icon":"mdi:timer-sand","device_class":"duration","unit_of_measurement":"min"})),
            ("door".into(), json!({"platform":"binary_sensor","unique_id":"$deviceid-door","state_topic":"$this/door","name":"Door","device_class":"door"})),
            ("door_lock".into(), json!({"platform":"binary_sensor","unique_id":"$deviceid-door_lock","state_topic":"$this/door_lock","name":"Door lock","device_class":"lock"})),
            ("drum_light".into(), json!({"platform":"binary_sensor","unique_id":"$deviceid-drum_light","state_topic":"$this/drum_light","name":"Drum light","icon":"mdi:lightbulb","entity_category":"diagnostic"})),
            ("remote_start".into(), json!({"platform":"binary_sensor","unique_id":"$deviceid-remote_start","state_topic":"$this/remote_start","name":"Remote start","icon":"mdi:play-circle-outline"})),
            ("add_garment".into(), json!({"platform":"binary_sensor","unique_id":"$deviceid-add_garment","state_topic":"$this/add_garment","name":"Add garment","icon":"mdi:tshirt-crew"})),
            ("turbo_wash".into(), json!({"platform":"binary_sensor","unique_id":"$deviceid-turbo_wash","state_topic":"$this/turbo_wash","name":"TurboWash","icon":"mdi:rocket-launch"})),
            ("tub_clean_count".into(), json!({"platform":"sensor","unique_id":"$deviceid-tub_clean_count","state_topic":"$this/tub_clean_count","name":"Washes since drum clean","icon":"mdi:washing-machine-alert","entity_category":"diagnostic"})),
            ("run_programme".into(), button_component("run_programme", "Run programme", "mdi:play-box-outline")),
            ("pause".into(), button_component("pause", "Pause", "mdi:pause-circle-outline")),
            ("resume".into(), button_component("resume", "Resume", "mdi:play-pause")),
            ("power_off".into(), button_component("power_off", "Power off", "mdi:power-off")),
            ("set_course".into(), select_component("set_course", "Set course", "mdi:tune-vertical", &stageable_courses, "set_course")),
            ("set_temp".into(), select_component("set_temp", "Set temperature", "mdi:thermometer", &[], "run_programme")),
            ("set_spin".into(), select_component("set_spin", "Set spin", "mdi:autorenew", &[], "run_programme")),
            ("set_rinse".into(), select_component("set_rinse", "Set rinse", "mdi:water", &[], "run_programme")),
        ]);

        let this = Arc::new(Self {
            core: core.clone(),
            state: Mutex::new(State::default()),
        });
        *this.core.config.lock() = Some(cfg);
        this.publish_config_inner();

        let dev = this.clone();
        thinq.on_data(Box::new(move |data| {
            if !strict_frame_valid(data) {
                return;
            }
            let Some(inner) = unwrap_aabb(data) else {
                return;
            };
            if let Some(rec) = process_enveloped_status(inner, 0x20, RECORD_LENGTH) {
                dev.process_status(rec);
            }
            dev.core.ack_after_processing(data);
        }));
        this
    }

    fn publish_config_inner(&self) {
        let Some(cfg) = self.core.config.lock().clone() else {
            return;
        };
        let avail = if self.state.lock().status.is_some() {
            "online"
        } else {
            "offline"
        };
        self.core
            .ha
            .publish_property(&self.core.id, "availability", avail.into());
        self.publish_command_availability();
        self.core.ha.publish_config(&self.core.id, &cfg);
        {
            let mut cache = self.core.publish_cache.lock();
            for key in ["set_course", "set_temp", "set_spin", "set_rinse"] {
                cache.remove(key);
            }
        }
        self.publish_staged();
    }

    fn publish_command_availability(&self) {
        let st = self.state.lock();
        let entries = [
            ("run_programme-available", st.command_available("run_programme")),
            ("pause-available", st.command_available("pause")),
            ("resume-available", st.command_available("resume")),
            ("power_off-available", st.command_available("power_off")),
            ("set_course-available", st.can_stage()),
        ];
        drop(st);
        for (k, ok) in entries {
            self.core.ha.publish_property(
                &self.core.id,
                k,
                if ok { "online" } else { "offline" }.into(),
            );
        }
    }

    fn set_staged(&self, profile: Option<Staged>) {
        let course_changed = {
            let mut st = self.state.lock();
            let prev_course = st.staged.map(|p| p.course);
            st.staged = profile;
            prev_course != profile.map(|p| p.course)
        };
        if course_changed {
            let prog = profile.and_then(|p| find_programme(p.course));
            let temp_opts = prog
                .map(|p| filtered_labels(TEMPERATURES, p.temps))
                .unwrap_or_default();
            let spin_opts = prog
                .map(|p| filtered_labels(SPINS, p.spins))
                .unwrap_or_default();
            let rinse_opts = prog
                .map(|p| filtered_labels(RINSES, p.rinses))
                .unwrap_or_default();
            let cfg_clone = {
                let mut cfg = self.core.config.lock();
                if let Some(c) = cfg.as_mut() {
                    if let Some(comp) = c.components.get_mut("set_temp") {
                        comp["options"] = json!(temp_opts);
                    }
                    if let Some(comp) = c.components.get_mut("set_spin") {
                        comp["options"] = json!(spin_opts);
                    }
                    if let Some(comp) = c.components.get_mut("set_rinse") {
                        comp["options"] = json!(rinse_opts);
                    }
                    Some(c.clone())
                } else {
                    None
                }
            };
            if let Some(c) = cfg_clone {
                self.core.ha.publish_config(&self.core.id, &c);
            }
        }
        self.publish_staged();
    }

    fn publish_staged(&self) {
        let staged = self.state.lock().staged;
        self.core.publish_property(
            "set_course",
            staged
                .and_then(|s| named(COURSES, s.course))
                .unwrap_or("None")
                .into(),
        );
        self.core.publish_property(
            "set_temp",
            staged
                .and_then(|s| named(TEMPERATURES, s.temp))
                .unwrap_or("None")
                .into(),
        );
        self.core.publish_property(
            "set_spin",
            staged
                .and_then(|s| named(SPINS, s.spin))
                .unwrap_or("None")
                .into(),
        );
        self.core.publish_property(
            "set_rinse",
            staged
                .and_then(|s| named(RINSES, s.rinse))
                .unwrap_or("None")
                .into(),
        );
    }

    fn stage_course(&self, course: u8) {
        let Some(prog) = find_programme(course) else {
            return;
        };
        if self.state.lock().staged.map(|s| s.course) == Some(course) {
            return;
        }
        self.set_staged(Some(Staged {
            course,
            temp: prog.default_temp,
            spin: prog.default_spin,
            rinse: prog.default_rinse,
        }));
    }

    fn process_status(&self, rec: &[u8]) {
        if rec.len() < RECORD_LENGTH || rec[0] != RECORD_MARKER {
            return;
        }
        let state = rec[STATE_OFFSET];
        let course = rec[COURSE_OFFSET];
        let flags = rec[FLAGS_OFFSET];
        let armed = (flags & REMOTE_START_ARMED) != 0;

        self.core
            .publish_property("status", named(STATUS, state).unwrap_or("None").into());
        self.core
            .publish_property("course", named(COURSES, course).unwrap_or("None").into());
        self.core.publish_property(
            "temp",
            named(TEMPERATURES, rec[TEMP_OFFSET]).unwrap_or("None").into(),
        );
        self.core.publish_property(
            "spin",
            named(SPINS, rec[SPIN_OFFSET]).unwrap_or("None").into(),
        );
        self.core.publish_property(
            "rinse",
            named(RINSES, rec[RINSE_OFFSET]).unwrap_or("None").into(),
        );
        self.core.publish_property(
            "soil",
            named(SOIL_LEVELS, rec[SOIL_OFFSET]).unwrap_or("None").into(),
        );
        self.core.publish_property(
            "tub_clean_count",
            PropertyValue::Int(i64::from(rec[TUB_CLEAN_COUNT_OFFSET])),
        );
        let rem = u16::from_be_bytes([rec[REMAINING_TIME_OFFSET], rec[REMAINING_TIME_OFFSET + 1]]);
        let ini = u16::from_be_bytes([rec[INITIAL_TIME_OFFSET], rec[INITIAL_TIME_OFFSET + 1]]);
        self.core
            .publish_property("remaining_time", PropertyValue::Int(i64::from(rem)));
        self.core
            .publish_property("initial_time", PropertyValue::Int(i64::from(ini)));
        self.core.publish_on_off("door", (flags & DOOR_CLOSED) == 0);
        self.core
            .publish_on_off("drum_light", (flags & DRUM_LIGHT_ON) != 0);
        self.core.publish_on_off("remote_start", armed);
        self.core
            .publish_on_off("add_garment", (flags & ADD_GARMENT_AVAILABLE) != 0);
        self.core.publish_on_off(
            "turbo_wash",
            (rec[WASH_OPTIONS_OFFSET] & TURBO_WASH_ON) != 0,
        );
        let lock = rec[DOOR_LOCK_OFFSET];
        let lock_val = match lock {
            0 => "ON",
            1 => "OFF",
            _ => "None",
        };
        self.core.publish_property("door_lock", lock_val.into());

        let (prev, was_staging, now_staging) = {
            let mut st = self.state.lock();
            let prev = st.status;
            let was = st.can_stage();
            st.status = Some(LiveStatus { state, armed });
            let now = st.can_stage();
            (prev, was, now)
        };
        if was_staging && !now_staging {
            self.set_staged(None);
        }
        if !was_staging && now_staging {
            self.stage_course(course);
        }
        if prev != Some(LiveStatus { state, armed }) {
            self.publish_command_availability();
        }
        if prev.is_none() {
            self.core
                .ha
                .publish_property(&self.core.id, "availability", "online".into());
        }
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
        self.state.lock().status = None;
        self.core.drop_device();
        self.set_staged(None);
        self.publish_command_availability();
    }
    fn set_property(&self, prop: &str, value: &str) {
        match prop {
            "run_programme" => {
                if !value.is_empty() {
                    return;
                }
                let (avail, staged) = {
                    let st = self.state.lock();
                    (st.command_available(prop), st.staged)
                };
                if !avail {
                    return;
                }
                let Some(profile) = staged else {
                    return;
                };
                let Some(prog) = find_programme(profile.course) else {
                    return;
                };
                if !prog.temps.contains(&profile.temp)
                    || !prog.spins.contains(&profile.spin)
                    || !prog.rinses.contains(&profile.rinse)
                {
                    return;
                }
                self.core.send(&programme_command(profile, prog));
                self.set_staged(None);
                self.publish_command_availability();
            }
            "pause" | "resume" | "power_off" => {
                if !value.is_empty() || !self.state.lock().command_available(prop) {
                    return;
                }
                let body = match prop {
                    "pause" => "F0E5000201FF010302",
                    "resume" => "F0E5000201FF010303",
                    "power_off" => "F0E5000201FF010200",
                    _ => return,
                };
                self.core.send(&hex_decode(body));
            }
            "set_course" => {
                if !self.state.lock().can_stage() {
                    return;
                }
                if let Some(course) = code_of(COURSES, value) {
                    self.stage_course(course);
                    self.publish_command_availability();
                }
            }
            "set_temp" | "set_spin" | "set_rinse" => {
                let (can, staged) = {
                    let st = self.state.lock();
                    (st.can_stage(), st.staged)
                };
                if !can {
                    return;
                }
                let Some(mut profile) = staged else {
                    return;
                };
                let Some(prog) = find_programme(profile.course) else {
                    return;
                };
                match prop {
                    "set_temp" => {
                        if let Some(c) = code_of(TEMPERATURES, value).filter(|c| prog.temps.contains(c)) {
                            profile.temp = c;
                            self.set_staged(Some(profile));
                        }
                    }
                    "set_spin" => {
                        if let Some(c) = code_of(SPINS, value).filter(|c| prog.spins.contains(c)) {
                            profile.spin = c;
                            self.set_staged(Some(profile));
                        }
                    }
                    "set_rinse" => {
                        if let Some(c) = code_of(RINSES, value).filter(|c| prog.rinses.contains(c)) {
                            profile.rinse = c;
                            self.set_staged(Some(profile));
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    fn publish_config(&self) {
        self.publish_config_inner();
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
    const MODEL_ID: &str = "N2V7_Y___W.B2_QEAP";

    const COTTON: &str = "aaff200a00a200013d000100ec00900a00000000000000000000000000000000000000000100900000000020040000000000000040002030000000000000040000000000000000000000000000000800000000000000000a030302082e00000000000000009300930000002e01009000000402200400000000000000400000300000000000000400000000000000000000000000000008000000000000000011b5bb";
    const WASHING_LOCKED: &str = "aaff200a00a2000241000100ec00900a030102014b00000000000000000e000e0000004b0b40900900010220040000000020000091000030000000000000040000000000000000000000000000000800000000000000000a030102014b00000000000000000e000e0000004b0b40900900010220040000000020000091010030000000000000040000000000000000000000000000000800000000000000004e0fbb";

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
    fn decodes_captures_enforces_strict_crc_and_gates_commands() {
        let (ha, thinq, dev) = make();
        assert_eq!(ha.device(DEVICE_ID).unwrap().availability.as_deref(), Some("offline"));

        // Corrupt CRC must be ignored and not acked
        let mut bad = hex_decode(COTTON);
        let len = bad.len();
        bad[len - 2] ^= 0xff;
        thinq.emit_data(&bad);
        assert!(thinq.sent().is_empty());
        assert_eq!(prop(&ha, "status"), None);

        // Valid COTTON standby frame
        thinq.emit_data(&hex_decode(COTTON));
        assert_eq!(ha.device(DEVICE_ID).unwrap().availability.as_deref(), Some("online"));
        assert_eq!(prop(&ha, "status"), Some("Standby".into()));
        assert_eq!(prop(&ha, "course"), Some("Cotton".into()));
        assert_eq!(prop(&ha, "temp"), Some("40 °C".into()));
        assert_eq!(prop(&ha, "spin"), Some("1200 rpm".into()));
        assert_eq!(prop(&ha, "rinse"), Some("2 rinses".into()));
        assert_eq!(prop(&ha, "remaining_time"), Some(PropertyValue::Int(147)));
        assert_eq!(prop(&ha, "remote_start"), Some("OFF".into()));
        assert_eq!(prop(&ha, "set_course-available"), Some("offline".into()));

        // Armed washing frame unlocks pause and power_off
        thinq.emit_data(&hex_decode(WASHING_LOCKED));
        assert_eq!(prop(&ha, "status"), Some("Washing".into()));
        assert_eq!(prop(&ha, "course"), Some("Quick 14".into()));
        assert_eq!(prop(&ha, "door_lock"), Some("OFF".into()));
        assert_eq!(prop(&ha, "remote_start"), Some("ON".into()));
        assert_eq!(prop(&ha, "turbo_wash"), Some("ON".into()));
        assert_eq!(prop(&ha, "pause-available"), Some("online".into()));
        assert_eq!(prop(&ha, "power_off-available"), Some("online".into()));
        assert_eq!(prop(&ha, "resume-available"), Some("offline".into()));

        thinq.reset_recorder();
        dev.set_property("pause", "");
        assert_eq!(
            hex_encode(&thinq.outbox()[0]),
            hex_encode(&rethink_core::wrap_aabb(&hex_decode("F0E5000201FF010302")))
        );
        thinq.reset_recorder();
        dev.set_property("resume", "");
        assert!(thinq.outbox().is_empty());

        // Armed standby lets user stage Quick 14 and run_programme
        let mut armed_standby = hex_decode(COTTON);
        // Current record starts at 15 + 72 = 87; set REMOTE_START_ARMED at +37
        armed_standby[15 + 72 + FLAGS_OFFSET] |= REMOTE_START_ARMED;
        let crc_at = armed_standby.len() - 3;
        let crc = crc16(&armed_standby[..crc_at]);
        armed_standby[crc_at] = (crc >> 8) as u8;
        armed_standby[crc_at + 1] = (crc & 0xff) as u8;
        thinq.emit_data(&armed_standby);

        assert_eq!(prop(&ha, "set_course"), Some("Cotton".into()));
        assert_eq!(prop(&ha, "run_programme-available"), Some("online".into()));
        dev.set_property("set_course", "Quick 14");
        assert_eq!(prop(&ha, "set_temp"), Some("20 °C".into()));
        dev.set_property("set_temp", "30 °C");
        thinq.reset_recorder();
        dev.set_property("run_programme", "");
        assert_eq!(
            hex_encode(&thinq.outbox()[0]),
            hex_encode(&rethink_core::wrap_aabb(&hex_decode(
                "F0E5000201FF090A4B1E031F0221012002340035017F00000301"
            )))
        );
    }
}
