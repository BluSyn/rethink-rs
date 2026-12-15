//! Per-model device handler modules.
//!
//! To add a new device:
//! 1. Create `devices/<module>.rs` with `create(...)` and `#[cfg(test)]` tests
//! 2. Add **one line** to the `register_devices!` table below
//!
//! Module names intentionally track LG `modelId` strings (double underscores, etc.).

#![allow(non_snake_case)]

pub mod washer_ctrl;

/// Declare modules + `modelId` factories from one table.
///
/// Syntax: `module_name => { "MODEL_ID" | "ALIAS" }`.
/// `t2` is ThinQ2 (`T2Factory`); `t1` is ThinQ1 (`T1Factory`).
macro_rules! register_devices {
    (
        t2 { $( $t2mod:ident => { $($t2id:literal)|+ } ),+ $(,)? }
        t1 { $( $t1mod:ident => { $($t1id:literal)|+ } ),+ $(,)? }
    ) => {
        $( pub mod $t2mod; )+
        $( pub mod $t1mod; )+

        pub fn t2_factory(model_id: &str) -> Option<crate::device_trait::T2Factory> {
            match model_id {
                $( $($t2id)|+ => Some($t2mod::create), )+
                _ => None,
            }
        }

        pub fn t1_factory(model_id: &str) -> Option<crate::device_trait::T1Factory> {
            match model_id {
                $( $($t1id)|+ => Some($t1mod::create), )+
                _ => None,
            }
        }

        pub fn all_t2_model_ids() -> Vec<&'static str> {
            vec![ $( $($t2id,)+ )+ ]
        }

        pub fn all_t1_model_ids() -> Vec<&'static str> {
            vec![ $( $($t1id,)+ )+ ]
        }
    };
}

register_devices! {
    t2 {
        pot_056905_ww => { "POT_056905_WW" },
        rac_056905_ww => { "RAC_056905_WW" | "RAC_0B0001_WW" },
        duct_626301_ww => { "DUCT_626301_WW" },
        csl_306406_ww => { "CSL_306406_WW" },
        cst_570004_ww => { "CST_570004_WW" | "CST_170004_WW" },
        win_056905_ww => { "WIN_056905_WW" },
        dev_2ref11eida__4 => { "2REF11EIDA__4" },
        dev_2ref11eidg__4 => { "2REF11EIDG__4" | "2REF11EBIW__4" },
        dev_2ref11eict__4 => { "2REF11EICT__4" },
        dev_2ref11eicdx_2 => { "2REF11EICDX_2" },
        dev_2ref11ebir__4 => { "2REF11EBIR__4" },
        dev_2ref11ebiax_4 => { "2REF11EBIAX_4" },
        dev_2ref11ebivpc4 => { "2REF11EBIVPC4" },
        dev_2ref12eicd__2 => { "2REF12EICD__2" },
        dev_2ref12eicda_2 => { "2REF12EICDA_2" },
        dev_2ref12eii_p_2 => { "2REF12EII_P_2" },
        dev_2ref12ejdd__2 => { "2REF12EJDD__2" },
        dev_2ref11eii__m2 => { "2REF11EII__M2" | "2REF12EII_N_2" },
        dev_2res1ve41pfa2 => { "2RES1VE41PFA2" },
        dev_2res1ve61nfa2 => { "2RES1VE61NFA2" },
        dev_2res2ve61nfa2 => { "2RES2VE61NFA2" },
        dev_2res1ve61pfa2 => { "2RES1VE61PFA2" },
        dev_2res1ve61pfc2 => { "2RES1VE61PFC2" },
        dev_2reb1glvb1__2 => { "2REB1GLVB1__2" },
        dev_2rebglub_2p__ => { "2REBGLUB_2P__" },
        dev_2rebglubd1p_a => { "2REBGLUBD1P_A" },
        dev_2res1ve600fwc => { "2RES1VE600FWC" | "2RES1VE61NFWA" | "2RES1VE61NFWC" },
        y_v8_y___w_b32qeuk => { "Y_V8_Y___W.B32QEUK" },
        y_v8_y___w_b_2qeuk => { "Y_V8_Y___W.B_2QEUK" },
        f_v8_y___w_b_2qeuk => {
            "F_V7_Y___W.B_2QEUK" | "F_V8_Y___W.B_2QEUK" | "F_V__Y___W.B_2QEUK" | "F_V7_Y___W.B__QEUK" | "F_V__Y___W.B__QEUK" | "F_V3_Y___W.B_2QEUK"
        },
        y_v8_f___w_b_2qeuk => { "Y_V8_F___W.B_2QEUK" },
        y_v8_f___w_b32qeuk => { "Y_V8_F___W.B32QEUK" },
        vcdwl2qeuk => { "VCDWL2QEUK" },
        vcchl2qeuk => { "VCCHL2QEUK" },
        f_v__f___w_b_1qeuk => { "F_V__F___W.B_1QEUK" | "F_V__F___W.B_2QEUK" | "F_VA_F___W.B__QEUK" | "F_V7_F___W.B__QEUK" },
        f_v7_f___w_b_2qeuk => { "F_V7_F___W.B_2QEUK" },
        f_v__f___w_b__qeuk => { "F_V__F___W.B__QEUK" },
        f_vb_f___w_b_2qeuk => { "F_VB_F___W.B_2QEUK" },
        f_v__f___w_b__econ => { "F_V__F___W.B__ECON" },
        f_vb_y___w_b_2qeuk => { "F_VB_Y___W.B_2QEUK" },
        f_c__y___w_a__qeuk => { "F_C__Y___W.A__QEUK" | "F_V7_Y___W.A__QEUK" },
        f_v__y___w_a__qeuk => { "F_V__Y___W.A__QEUK" },
        g2v7_y___w_b_2qeuk => { "G2V7_Y___W.B_2QEUK" },
        n2v7_y___w_b2_qeap => { "N2V7_Y___W.B2_QEAP" },
        h11 => { "H11" },
        n17 => { "N17" },
        n02 => { "N02" },
        d0211 => { "D0211" | "D2211" },
        d2201 => { "D2201" },
        d30 => { "D30" | "D3210" },
        t1789efh_f => { "T1789EFH_F" | "T1872EFHU_F" | "T1872EFFSD_F" },
        t17a1efhu_f => { "T17A1EFHU_F" },
        tltu7cbp => { "TLTU7CBP" },
        rv13u6am8w_d_us_wifi => { "RV13U6AM8W_D_US_WIFI" | "RV13U7JS9W_D_US_WIFI" },
        rv13d5jsd_d_us => { "RV13D5JSD_D_US" },
        f3l2cyu__ => { "F3L2CYU__" },
        f3p2cyube__ => { "F3P2CYUBE__" | "F3P2CYUBW__" },
        f3m2cyk__ => { "F3M2CYK__" },
        f3p2cyvat__ => { "F3P2CYVAT__" },
        f3p3cyk2_ => { "F3P3CYK2_" },
        f3l7cyk5w_us_wifi => { "F3L7CYK5W_US_WIFI" },
        vic2_799_us_factory => { "VIC2_799_US_FACTORY" },
        rv13b6bsd_d_us_wifi => { "RV13B6BSD_D_US_WIFI" },
        rv13b6es_d_us_wifi => { "RV13B6ES_D_US_WIFI" },
        rv13b6am_d_us_wifi => { "RV13B6AM_D_US_WIFI" },
        rv13d4asjw_d_us => { "RV13D4ASJW_D_US" },
        w3s1cvk2evs_d_us => { "W3S1CVK2EVS_D_US" },
        rh10v9_ch => { "RH10V9_CH" },
        wtl_fxu_bdv_na_01 => { "WTL_FXU_BDV_NA_01" },
        f3s1cwkb__ => { "F3S1CWKB__" },
        f3s1cwk__ => { "F3S1CWK__" },
        rv13s1amjw_us => { "RV13S1AMJW_US" },
        fakpk21021 => { "FAKPK21021" },
        bdh_d39301_kr => { "BDH_D39301_KR" },
        dhum_056905_ww => { "DHUM_056905_WW" },
        dhum_231006_ww => { "DHUM_231006_WW" },
        hum_056905_ww => { "HUM_056905_WW" },
        wht_056905_ww => { "WHT_056905_WW" },
        studio_hood => { "STUDIO_HOOD" },
        hwwa9k_f2 => { "HWWA9K_F2" },
        dev_1wpu4cigcr__2 => { "1WPU4CIGCR__2" },
        dev_1wpd6cmidr__3 => { "1WPD6CMIDR__3" },
        pac_910604_ww => { "PAC_910604_WW" },
        air_910604_ww => { "AIR_910604_WW" },
        st_b_e4h01y_apl => { "ST_B_E4H01Y_APL" },
        f24vdd => { "F24VDD" },
        s5mpc => { "S5MPC" },
        rc90u2_ww => { "RC90U2_WW" | "RC90V9_WW" | "RC90V9_AUS" },
        rh90v9_ww => { "RH90V9_WW" },
        rh16_t_kr => { "RH16_T_KR" },
        wfv474pgv => { "WFV474PGV" },
        wmvem1825 => { "WMVEM1825" },
        wmhes1738 => { "WMHES1738" },
        wmvel2137 => { "WMVEL2137" },
        wmvef1337f => { "WMVEF1337F" },
        fafxu25006 => { "FAFXU25006" },
        fafxu22007 => { "FAFXU22007" },
        fatiu21019 => { "FATIU21019" },
        bdh_d30007_us => { "BDH_D30007_US" | "BDH_VI2105_US" },
        bdh_hi2103_eu => { "BDH_HI2103_EU" },
        bdvg_fx0003_us => { "BDVG_FX0003_US" },
        udv_ti4441_us => { "UDV_TI4441_US" },
        mi2u7b => { "MI2U7B" },
        wlsi_633_ => { "WLSI_633_" },
        wlrel6323s => { "WLREL6323S" },
        wlsel6333f => { "WLSEL6333F" },
        wlrgl5825f => { "WLRGL5825F" },
        y_vb_y___w_b32qeuk => { "Y_VB_Y___W.B32QEUK" },
        y_vb_f___w_b32qeuk => { "Y_VB_F___W.B32QEUK" },
        sdh_gvx5_6211 => { "SDH_GVX5_6211" },
        tlve5bb => { "TLVE5BB" },
        tlxa5cfph => { "TLXA5CFPH" },
        dev_2reft1dic4p_u => { "2REFT1DIC4P_U" },
        dev_2reftbdii4p_u => { "2REFTBDII4P_U" },
        dev_2reftadbn3__u => { "2REFTADBN3__U" },
        vent_725601_ww => { "VENT_725601_WW" | "VENT_725601" | "Z-H0151B2SR" },
        hwwa9s_f2u => { "HWWA9S_F2U" },
        v_v__f___w_b_2qeuk => { "V_V__F___W.B_2QEUK" },
        v_v__y___w_b_2qeuk => { "V_V__Y___W.B_2QEUK" },
    }
    t1 {
        wtdn3 => { "WTDN3" },
        wtwn3 => { "WTWN3" | "WTWN3H" },
        f3l2cnv4w_wifi => { "F3L2CNV4W_WIFI" },
        rac_056905_ww_t1 => { "RAC_056905_WW" },
        f3l2cyv5w_wifi => { "F3L2CYV5W_WIFI" },
        rc90u2_ww_t1 => { "RC90U2_WW" },
        dev_2ref11eid___2 => { "2REF11EID___2" },
    }
}
