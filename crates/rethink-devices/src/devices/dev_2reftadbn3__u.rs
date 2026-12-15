//! 2REFTADBN3__U — LG GF-B505PL refrigerator (read-only, 65-byte AABB status).
//!
//! Same field order as the 68-byte family (`fridge_common` `STATUS_FIELDS`),
//! three bytes shorter. `auto_ack` is on so the appliance stops repeating event
//! frames and keeps pushing `10EC` status updates. Port of upstream PR #401.

use crate::device_trait::DeviceHandler;
use crate::devices::washer_ctrl::request_fridge_status;
use crate::fridge_common::{
    convert_freezer_temperature, convert_fridge_temperature, TemperatureUnit,
};
use rethink_core::device_base::{default_config, process_common_status, AabbDeviceCore};
use rethink_core::{HaConnection, Metadata, PropertyValue, Thinq2Device};
use rethink_util::sync::Mutex;
use serde_json::json;
use std::sync::Arc;

const STATUS_LENGTH: usize = 65;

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
        let uom = match unit {
            TemperatureUnit::C => "°C",
            TemperatureUnit::F => "°F",
        };
        let mut cfg = default_config(&self.meta, Some(json!({"name": "LG Fridge"})));
        cfg.components = [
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
                "fridge_setpoint".into(),
                json!({
                    "platform": "sensor",
                    "device_class": "temperature",
                    "unique_id": "$deviceid-fridge_setpoint",
                    "state_topic": "$this/fridge_setpoint",
                    "name": "Fridge temperature",
                    "unit_of_measurement": uom,
                }),
            ),
            (
                "freezer_setpoint".into(),
                json!({
                    "platform": "sensor",
                    "device_class": "temperature",
                    "unique_id": "$deviceid-freezer_setpoint",
                    "state_topic": "$this/freezer_setpoint",
                    "name": "Freezer temperature",
                    "unit_of_measurement": uom,
                }),
            ),
            (
                "express_freeze".into(),
                json!({
                    "platform": "binary_sensor",
                    "icon": "mdi:snowflake",
                    "unique_id": "$deviceid-express_freeze",
                    "state_topic": "$this/express_freeze",
                    "name": "Express Freeze",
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
        }
    }

    fn process_status(&self, status: &[u8]) {
        let unit = if status[8] != 0 {
            TemperatureUnit::C
        } else {
            TemperatureUnit::F
        };
        self.set_temperature_unit(unit);
        self.core.publish_on_off("door", status[7] == 1);
        self.core.publish_property(
            "fridge_setpoint",
            PropertyValue::Int(i64::from(convert_fridge_temperature(
                unit,
                i32::from(status[1]),
            ))),
        );
        self.core.publish_property(
            "freezer_setpoint",
            PropertyValue::Int(i64::from(convert_freezer_temperature(
                unit,
                i32::from(status[2]),
            ))),
        );
        self.core.publish_on_off("express_freeze", status[3] == 2);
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
    fn set_property(&self, _prop: &str, _value: &str) {}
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
    use crate::test_support::{make_t2, DEVICE_ID};
    use rethink_core::{hex_decode, hex_encode, MockHaConnection};

    const MODEL_ID: &str = "2REFTADBN3__U";

    // Real packets captured from LG GF-B505PL (upstream PR #401).
    const SAMPLE_STATUS: &str = "AA4710EB02060401FFFFFF00010001FFFFFFFFFFFF00FFFFFFFFFFFFFFFF010101FF00FFFFFFFFFFFFFFFFFF01FF00FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF007812BB";
    const SAMPLE_DOOR_OPEN: &str = "AA8810EC02060401FFFFFF00010001FFFFFFFFFFFF00FFFFFFFFFFFFFFFF010101FF00FFFFFFFFFFFFFFFFFF01FF00FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF007802060401FFFFFF01010001FFFFFFFFFFFF00FFFFFFFFFFFFFFFF010101FF00FFFFFFFFFFFFFFFFFF01FF00FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF0078B0BB";
    const SAMPLE_EXPRESS_ON: &str = "AA8810EC02060401FFFFFF01010001FFFFFFFFFFFF00FFFFFFFFFFFFFFFF010101FF00FFFFFFFFFFFFFFFFFF01FF00FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF007802060402FFFFFF01010001FFFFFFFFFFFF00FFFFFFFFFFFFFFFF010101FF00FFFFFFFFFFFFFFFFFF01FF00FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF0078B2BB";
    const SAMPLE_EXPRESS_OFF: &str = "AA8810EC02060402FFFFFF01010001FFFFFFFFFFFF00FFFFFFFFFFFFFFFF010101FF00FFFFFFFFFFFFFFFFFF01FF00FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF007802060401FFFFFF01010001FFFFFFFFFFFF00FFFFFFFFFFFFFFFF010101FF00FFFFFFFFFFFFFFFFFF01FF00FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF0078B2BB";
    const SAMPLE_DOOR_CLOSED: &str = "AA8810EC02060401FFFFFF01010001FFFFFFFFFFFF00FFFFFFFFFFFFFFFF010101FF00FFFFFFFFFFFFFFFFFF01FF00FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF007802060401FFFFFF00010001FFFFFFFFFFFF00FFFFFFFFFFFFFFFF010101FF00FFFFFFFFFFFFFFFFFF01FF00FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF0078B0BB";
    const SAMPLE_EVENT: &str = "AA13107200010A000000000000000000001FBB";

    fn prop(ha: &MockHaConnection, k: &str) -> Option<PropertyValue> {
        ha.device(DEVICE_ID)?.properties.get(k).cloned()
    }

    #[test]
    fn captured_status_publishes_setpoints_door_and_express_freeze() {
        let (ha, thinq, _dev) = make_t2(MODEL_ID, create);
        thinq.emit_data(&hex_decode(SAMPLE_STATUS));

        let comps = ha.device(DEVICE_ID).unwrap().config.unwrap().components;
        assert_eq!(comps["fridge_setpoint"]["unit_of_measurement"], json!("°C"));
        assert_eq!(comps["freezer_setpoint"]["unit_of_measurement"], json!("°C"));
        assert_eq!(prop(&ha, "fridge_setpoint"), Some(PropertyValue::Int(2)));
        assert_eq!(prop(&ha, "freezer_setpoint"), Some(PropertyValue::Int(-18)));
        assert_eq!(prop(&ha, "door"), Some("OFF".into()));
        assert_eq!(prop(&ha, "express_freeze"), Some("OFF".into()));

        thinq.emit_data(&hex_decode(SAMPLE_DOOR_OPEN));
        assert_eq!(prop(&ha, "door"), Some("ON".into()));
        thinq.emit_data(&hex_decode(SAMPLE_EXPRESS_ON));
        assert_eq!(prop(&ha, "express_freeze"), Some("ON".into()));
        thinq.emit_data(&hex_decode(SAMPLE_EXPRESS_OFF));
        assert_eq!(prop(&ha, "express_freeze"), Some("OFF".into()));
        thinq.emit_data(&hex_decode(SAMPLE_DOOR_CLOSED));
        assert_eq!(prop(&ha, "door"), Some("OFF".into()));
    }

    #[test]
    fn event_frames_are_acked_and_start_requests_status() {
        let (_ha, thinq, dev) = make_t2(MODEL_ID, create);
        thinq.reset_recorder();
        thinq.emit_data(&hex_decode(SAMPLE_EVENT));
        let sent = thinq.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].cmd, "ack");
        assert_eq!(sent[0].msg_type, 1);
        assert_eq!(sent[0].data, json!("AA08F00072044DBB"));

        thinq.reset_recorder();
        dev.start();
        assert_eq!(
            hex_encode(&thinq.outbox()[0]),
            "AA0EF0ED1211010000010400EBBB"
        );
    }
}
