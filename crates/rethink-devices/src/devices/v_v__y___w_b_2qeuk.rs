//! V_V__Y___W.B_2QEUK — LG F4X1009NWB front-load washer.
//!
//! Uses `f_v8_y___w_b_2qeuk`'s 39-byte status record inside `0x20` envelopes with `auto_ack`
//! enabled so the appliance stops retransmitting each envelope. Port of upstream PR #368.

use super::f_v8_y___w_b_2qeuk::Device;
use crate::device_trait::DeviceHandler;
use rethink_core::{HaConnection, Metadata, Thinq2Device};
use std::sync::Arc;

pub fn create(
    ha: Arc<dyn HaConnection>,
    thinq: Arc<dyn Thinq2Device>,
    meta: Metadata,
) -> Arc<dyn DeviceHandler> {
    Device::with_auto_ack(ha, thinq, meta, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rethink_core::{hex_decode, MockHaConnection, MockThinq2Device, PropertyValue};

    const DEVICE_ID: &str = "test-id";
    const STANDBY: &str = "AAFF200A00390008FE000100EB002700000100000000000000000000000000000000000000002F00880000000000000000000000000015AEBB";
    const WASHING: &str = "AAFF200A00390009A6000100EB0027000006001C001E220003050201000000004000000101002F0088000002000001000000000000003CCEBB";

    fn make() -> (Arc<MockHaConnection>, Arc<MockThinq2Device>, Arc<dyn DeviceHandler>) {
        let ha = MockHaConnection::new();
        let meta = Metadata::new("V_V__Y___W.B_2QEUK", "V_V__Y___W.B_2QEUK", "2.11.207");
        let thinq = MockThinq2Device::new(DEVICE_ID, meta.clone());
        let dev = create(ha.clone(), thinq.clone(), meta);
        (ha, thinq, dev)
    }

    fn prop(ha: &MockHaConnection, k: &str) -> Option<PropertyValue> {
        ha.device(DEVICE_ID)?.properties.get(k).cloned()
    }

    #[test]
    fn enveloped_standby_and_washing_decode_and_ack() {
        let (ha, thinq, _dev) = make();
        thinq.emit_data(&hex_decode(STANDBY));
        assert_eq!(prop(&ha, "status"), Some("Standby".into()));
        assert!(
            thinq.sent().iter().any(|m| m.cmd == "ack"),
            "auto_ack must ack envelopes"
        );

        thinq.emit_data(&hex_decode(WASHING));
        assert_eq!(prop(&ha, "status"), Some("Washing".into()));
        assert_eq!(prop(&ha, "course"), Some("Quick 30".into()));
        assert_eq!(prop(&ha, "initial_time"), Some(PropertyValue::Int(30)));
        assert_eq!(prop(&ha, "remaining_time"), Some(PropertyValue::Int(28)));
        assert_eq!(prop(&ha, "door_lock"), Some("OFF".into()));
    }
}
