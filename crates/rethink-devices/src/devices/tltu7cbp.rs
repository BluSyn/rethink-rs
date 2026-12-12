//! TLTU7CBP — LG WT7400CV top-load washer.
//!
//! Shares `t1789efh_f`'s record layout, course codes, and commands, with 29-byte
//! enveloped status (`0x20`), Cold Wash sensor, `hours * 256 + min` initial time,
//! Remote Start gating on Start/Resume, halved rinse count on Start, and
//! soak/delay/smart-course fields (including `FF FF` delay resume). Port of upstream PR #383.

use super::t1789efh_f::Device;
use crate::device_trait::DeviceHandler;
use rethink_core::{HaConnection, Metadata, Thinq2Device};
use std::sync::Arc;

pub fn create(
    ha: Arc<dyn HaConnection>,
    thinq: Arc<dyn Thinq2Device>,
    meta: Metadata,
) -> Arc<dyn DeviceHandler> {
    Device::with_variant(ha, thinq, meta, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rethink_core::{hex_decode, hex_encode, MockHaConnection, MockThinq2Device, PropertyValue};

    const DEVICE_ID: &str = "test-id";
    const MODEL_ID: &str = "TLTU7CBP";

    const COLD_WASH: &str = "AAFF200A004C00CE98000100EC003A0000010038003801000303040000000040000000000000000064000000000001011A042A010003030200000000200000000000000000640000005AF3BB";
    const HEAVY_DUTY: &str = "AAFF200A004C00A902000100EC003A000001003800380100030304000000004000000000000000006400000000000101200430020005030400000000000000000000000000640000009592BB";
    const OFF_AFTER_TUB_CLEAN: &str = "AAFF200A004C00CEAF000100EC003A000001010804180C000103050000000000000000000000000064000000000000010804180C0001030500000000000000000001000000640000006E99BB";
    const SMART_STARTED: &str = "AAFF200A004C00D70B000100EC003A000001003800380100030304000000004400010000000000006400000400000300380038010001020400000000440001000001640000640000049063BB";
    const SMART_PAUSED: &str = "AAFF200A004C00D712000100EC003A00000300380038010001020400000000440001000001640000640000000000020038003801000102040000000044000100000364000064000000C382BB";
    const DELAY_ARMED: &str = "AAFF200A004C00F18D000100EC003A000001013105051900030204020001000021010000000000006401000000000101310505190003020402000100042101000000000000640100002BC0BB";
    const DELAY_PAUSED: &str = "AAFF200A004C00F198000100EC003A00000902080828190003020404000100042101000001000000640100000000020208082819000302040400010004210100000900000064010000C41ABB";
    const TWO_EXTRA_RINSES_ARMED: &str = "AAFF200A004C00F2CE000100EC003A000001023109150200050304040001000021010000000000006401000000000102310915020005030404000100042101000000000000640100008804BB";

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
    fn enveloped_status_cold_wash_initial_time_and_off_clears_selection() {
        let (ha, thinq, _) = make();
        thinq.emit_data(&hex_decode(COLD_WASH));
        assert_eq!(prop(&ha, "cold_wash"), Some("ON".into()));
        assert_eq!(prop(&ha, "turbo_wash"), Some("OFF".into()));
        // 04 2A -> 282 = 1*256 + 26 -> 86 min
        assert_eq!(prop(&ha, "initial_time"), Some(PropertyValue::Int(86)));
        assert_eq!(prop(&ha, "remaining_time"), Some(PropertyValue::Int(86)));

        thinq.emit_data(&hex_decode(OFF_AFTER_TUB_CLEAN));
        assert_eq!(prop(&ha, "status"), Some("Off".into()));
        assert_eq!(prop(&ha, "course"), Some("Not selected".into()));
        assert_eq!(prop(&ha, "soil"), Some("Not selected".into()));
        assert_eq!(prop(&ha, "temp"), Some("Not selected".into()));
        assert_eq!(prop(&ha, "delay_wash"), Some(PropertyValue::Int(0)));
        assert_eq!(prop(&ha, "downloaded_course"), Some("Small Load".into()));
    }

    #[test]
    fn start_is_gated_on_remote_start_and_encodes_smart_soak_rinse_and_delay() {
        let (_, thinq, dev) = make();
        thinq.emit_data(&hex_decode(HEAVY_DUTY));
        thinq.reset_recorder();
        dev.set_property("start", "PRESS");
        assert!(thinq.outbox().is_empty(), "unarmed start must be ignored");

        thinq.emit_data(&hex_decode(SMART_STARTED));
        thinq.reset_recorder();
        dev.set_property("start", "PRESS");
        assert_eq!(
            hex_encode(&thinq.outbox()[0]),
            "AA15F026010102040000000000000064400003D1BB"
        );

        thinq.emit_data(&hex_decode(SMART_PAUSED));
        thinq.reset_recorder();
        dev.set_property("start", "PRESS");
        assert_eq!(
            hex_encode(&thinq.outbox()[0]),
            "AA15F026010102040000000000000064400001D7BB"
        );

        thinq.emit_data(&hex_decode(DELAY_ARMED));
        thinq.reset_recorder();
        dev.set_property("start", "PRESS");
        let h = hex_encode(&thinq.outbox()[0]);
        assert_eq!(&h[4..h.len() - 4], "F026190302040100000001010000002103");

        thinq.emit_data(&hex_decode(TWO_EXTRA_RINSES_ARMED));
        thinq.reset_recorder();
        dev.set_property("start", "PRESS");
        let h = hex_encode(&thinq.outbox()[0]);
        assert_eq!(&h[4..h.len() - 4], "F026020503040200000001010000002103");

        thinq.emit_data(&hex_decode(DELAY_PAUSED));
        thinq.reset_recorder();
        dev.set_property("start", "PRESS");
        assert_eq!(
            hex_encode(&thinq.outbox()[0]),
            "AA15F026190302040400000001FFFF0000210149BB"
        );
    }
}
