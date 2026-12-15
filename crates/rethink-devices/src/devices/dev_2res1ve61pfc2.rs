//! 2RES1VE61PFC2 — UK/EU side-by-side refrigerator with Door-in-Door, Craft Ice,
//! Display Lock, and Pure N Fresh.
//!
//! Extends `2RES1VE61PFA2` with `craft_ice_mode` (`select`, `[25]`), `display_lock`
//! (`binary_sensor`, `[10]`), and `fresh_air_filter_replace` (`binary_sensor`, `[4]`).
//! Port of upstream PR #396.

use crate::device_trait::DeviceHandler;
use crate::devices::dev_2res1ve61pfa2::Device;
use rethink_core::{HaConnection, Metadata, Thinq2Device};
use std::sync::Arc;

pub fn create(
    ha: Arc<dyn HaConnection>,
    thinq: Arc<dyn Thinq2Device>,
    meta: Metadata,
) -> Arc<dyn DeviceHandler> {
    Device::with_pfc2(ha, thinq, meta, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{emit_inner, make_t2, prop, DEVICE_ID};
    use rethink_core::hex_decode;

    fn status_payload(fresh_air: u8, display_lock: u8, craft_ice: u8) -> Vec<u8> {
        // Based on 2RES1VE61PFA2 27-byte 10EB status: 2 C / -23 C, doors closed, Celsius.
        let mut inner = hex_decode("10eb0206090107000200010001ffffff00ff0001ffffffffffffff0202");
        inner[2 + 4] = fresh_air;
        inner[2 + 10] = display_lock;
        inner[2 + 25] = craft_ice;
        inner
    }

    #[test]
    fn decodes_craft_ice_display_lock_and_fresh_air_filter() {
        let (ha, thinq, dev) = make_t2("2RES1VE61PFC2", create);
        emit_inner(&thinq, &status_payload(7, 1, 2));

        let comps = ha.device(DEVICE_ID).unwrap().config.unwrap().components;
        assert_eq!(comps["craft_ice_mode"]["platform"], "select");
        assert_eq!(comps["display_lock"]["platform"], "binary_sensor");
        assert_eq!(
            comps["fresh_air_filter_replace"]["platform"],
            "binary_sensor"
        );
        assert_eq!(prop(&ha, "fridge_setpoint").as_deref(), Some("2"));
        assert_eq!(prop(&ha, "craft_ice_mode").as_deref(), Some("6 balls"));
        assert_eq!(prop(&ha, "display_lock").as_deref(), Some("OFF"));
        assert_eq!(prop(&ha, "fresh_air_filter_replace").as_deref(), Some("OFF"));

        emit_inner(&thinq, &status_payload(4, 2, 1));
        assert_eq!(prop(&ha, "craft_ice_mode").as_deref(), Some("3 balls"));
        assert_eq!(prop(&ha, "display_lock").as_deref(), Some("ON"));
        assert_eq!(prop(&ha, "fresh_air_filter_replace").as_deref(), Some("ON"));

        emit_inner(&thinq, &status_payload(7, 1, 9));
        assert_eq!(prop(&ha, "craft_ice_mode").as_deref(), Some("None"));

        thinq.reset_recorder();
        dev.set_property("craft_ice_mode", "3 balls");
        assert_eq!(thinq.outbox().len(), 1);
        let frame = &thinq.outbox()[0];
        let inner = &frame[2..frame.len() - 2];
        assert_eq!(&inner[..2], &[0xf0, 0x17]);
        assert_eq!(inner.len(), 2 + 41);
        assert_eq!(inner[2 + 25], 1);

        thinq.reset_recorder();
        dev.set_property("craft_ice_mode", "invalid");
        assert!(thinq.outbox().is_empty());
    }
}
