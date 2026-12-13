//! Inventário estático e read-only dos métodos WMI Xiaomi medidos.
//!
//! As referências RE são caminhos absolutos da árvore `C:\Projects\xiaomi-re`.
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WmiClass {
    MiCommonInterface,
    HqWmiCommonInterface,
    DbiCommonInterface,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WmiAccess {
    Read,
    Write,
    ReadWrite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WmiRisk {
    Low,
    Medium,
    High,
    Critical,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct WmiMethodEntry {
    pub class_name: &'static str,
    pub class: WmiClass,
    pub method: &'static str,
    pub method_id: u8,
    pub access: WmiAccess,
    pub risk: WmiRisk,
    /// Regra de exposição. Métodos sem prova suficiente são explicitamente bloqueados.
    pub allowlist_gate: &'static str,
    pub re_evidence: &'static str,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct WmaaReadMode {
    pub name: &'static str,
    pub fun2: u16,
    pub fun3: u16,
    pub observed_effect: &'static str,
    pub risk: WmiRisk,
    pub allowlist_gate: &'static str,
    pub re_evidence: &'static str,
}

pub const WMI_METHODS: [WmiMethodEntry; 14] = [
    WmiMethodEntry { class_name: "MICommonInterface", class: WmiClass::MiCommonInterface, method: "MiInterface", method_id: 1, access: WmiAccess::ReadWrite, risk: WmiRisk::Critical, allowlist_gate: "FUN1=0xFA00 limitado a allowlist S32-002; FUN1=0xFB00 pode escrever e não é exposto pelo inventário", re_evidence: r"C:\Projects\xiaomi-re\report\wmi-live\WMI-METHODS.csv:2; C:\Projects\xiaomi-re\report\wmi-live\WMAA-LIVE.md:105-115" },
    WmiMethodEntry { class_name: "HQWmiCommonInterface", class: WmiClass::HqWmiCommonInterface, method: "ChangeBootOption", method_id: 1, access: WmiAccess::Write, risk: WmiRisk::High, allowlist_gate: "Comando existente: envelope tipado + gate de elevação; não chamar via inventário", re_evidence: r"C:\Projects\xiaomi-re\report\wmi-live\WMI-METHODS.csv:3; C:\Projects\xiaomi-re\report\ROUND3.md:93-106" },
    WmiMethodEntry { class_name: "HQWmiCommonInterface", class: WmiClass::HqWmiCommonInterface, method: "LoadDefault", method_id: 2, access: WmiAccess::Write, risk: WmiRisk::High, allowlist_gate: "Comando existente: confirmação tipada + gate de elevação; não chamar via inventário", re_evidence: r"C:\Projects\xiaomi-re\report\wmi-live\WMI-METHODS.csv:4; C:\Projects\xiaomi-re\report\ROUND3.md:93-106" },
    WmiMethodEntry { class_name: "HQWmiCommonInterface", class: WmiClass::HqWmiCommonInterface, method: "S5RTCWakeEnable", method_id: 3, access: WmiAccess::Write, risk: WmiRisk::Medium, allowlist_gate: "Comando existente: booleano tipado + gate de elevação; não chamar via inventário", re_evidence: r"C:\Projects\xiaomi-re\report\wmi-live\WMI-METHODS.csv:5; C:\Projects\xiaomi-re\report\ROUND3.md:93-106" },
    WmiMethodEntry { class_name: "HQWmiCommonInterface", class: WmiClass::HqWmiCommonInterface, method: "EnablePXEBoot", method_id: 4, access: WmiAccess::Write, risk: WmiRisk::High, allowlist_gate: "Comando existente: booleano tipado + gate de elevação; não chamar via inventário", re_evidence: r"C:\Projects\xiaomi-re\report\wmi-live\WMI-METHODS.csv:6; C:\Projects\xiaomi-re\report\ROUND3.md:93-106" },
    WmiMethodEntry { class_name: "HQWmiCommonInterface", class: WmiClass::HqWmiCommonInterface, method: "LoadDefaultKey", method_id: 5, access: WmiAccess::Write, risk: WmiRisk::Critical, allowlist_gate: "Gate: bloqueado, sem comando/caminho autorizado", re_evidence: r"C:\Projects\xiaomi-re\report\wmi-live\WMI-METHODS.csv:7" },
    WmiMethodEntry { class_name: "HQWmiCommonInterface", class: WmiClass::HqWmiCommonInterface, method: "ClearKey", method_id: 6, access: WmiAccess::Write, risk: WmiRisk::Critical, allowlist_gate: "Gate: bloqueado, sem comando/caminho autorizado", re_evidence: r"C:\Projects\xiaomi-re\report\wmi-live\WMI-METHODS.csv:8" },
    WmiMethodEntry { class_name: "HQWmiCommonInterface", class: WmiClass::HqWmiCommonInterface, method: "SetOOBTestMode", method_id: 7, access: WmiAccess::Write, risk: WmiRisk::High, allowlist_gate: "Gate: bloqueado, sem comando/caminho autorizado", re_evidence: r"C:\Projects\xiaomi-re\report\wmi-live\WMI-METHODS.csv:9" },
    WmiMethodEntry { class_name: "HQWmiCommonInterface", class: WmiClass::HqWmiCommonInterface, method: "ClearOOBTestMode", method_id: 8, access: WmiAccess::Write, risk: WmiRisk::Medium, allowlist_gate: "Gate: bloqueado, sem comando/caminho autorizado", re_evidence: r"C:\Projects\xiaomi-re\report\wmi-live\WMI-METHODS.csv:10" },
    WmiMethodEntry { class_name: "HQWmiCommonInterface", class: WmiClass::HqWmiCommonInterface, method: "SetPerformanceMode", method_id: 9, access: WmiAccess::Write, risk: WmiRisk::Medium, allowlist_gate: "Comando existente: enum tipado + gate de elevação; não chamar via inventário", re_evidence: r"C:\Projects\xiaomi-re\report\wmi-live\WMI-METHODS.csv:11; C:\Projects\xiaomi-re\report\ROUND3.md:93-106" },
    WmiMethodEntry { class_name: "HQWmiCommonInterface", class: WmiClass::HqWmiCommonInterface, method: "WifiCountryCode", method_id: 10, access: WmiAccess::Write, risk: WmiRisk::High, allowlist_gate: "Comando existente: country code allowlisted + gate de elevação; não chamar via inventário", re_evidence: r"C:\Projects\xiaomi-re\report\wmi-live\WMI-METHODS.csv:12; C:\Projects\xiaomi-re\report\ROUND3.md:93-106" },
    WmiMethodEntry { class_name: "HQWmiCommonInterface", class: WmiClass::HqWmiCommonInterface, method: "ShippingCountryCode", method_id: 11, access: WmiAccess::Write, risk: WmiRisk::Medium, allowlist_gate: "Comando existente: country code allowlisted + gate de elevação; não chamar via inventário", re_evidence: r"C:\Projects\xiaomi-re\report\wmi-live\WMI-METHODS.csv:13; C:\Projects\xiaomi-re\report\ROUND3.md:93-106" },
    WmiMethodEntry { class_name: "DBICommonInterface", class: WmiClass::DbiCommonInterface, method: "S5RTCWakeEnable", method_id: 1, access: WmiAccess::Write, risk: WmiRisk::Medium, allowlist_gate: "Gate: bloqueado, escrita não exercitada nem exposta", re_evidence: r"C:\Projects\xiaomi-re\report\wmi-live\WMI-METHODS.csv:14" },
    WmiMethodEntry { class_name: "DBICommonInterface", class: WmiClass::DbiCommonInterface, method: "GetODMSSID", method_id: 2, access: WmiAccess::Read, risk: WmiRisk::Low, allowlist_gate: "Gate: bloqueado, leitura devolveu erro de parâmetros; não exposta", re_evidence: r"C:\Projects\xiaomi-re\report\wmi-live\WMI-METHODS.csv:15" },
];

pub const WMAA_READ_MODES: [WmaaReadMode; 8] = [
    WmaaReadMode { name: "qfan", fun2: 0x0800, fun3: 0x00, observed_effect: "Leitura do QFAN; com valor 9 re-aplica NTDP de forma idempotente, logo tem efeito colateral observado", risk: WmiRisk::Medium, allowlist_gate: "Allowlist S32-002: apenas este par com FUN1=0xFA00", re_evidence: r"C:\Projects\xiaomi-re\report\wmi-live\WMAA-LIVE.md:34-36,79-101,105-115" },
    WmaaReadMode { name: "miut", fun2: 0x0A00, fun3: 0x05, observed_effect: "Leitura MI usage type; nenhum efeito colateral medido", risk: WmiRisk::Low, allowlist_gate: "Allowlist S32-002: apenas este par com FUN1=0xFA00", re_evidence: r"C:\Projects\xiaomi-re\report\wmi-live\WMAA-LIVE.md:34-37,105-115" },
    WmaaReadMode { name: "wmid", fun2: 0x0A00, fun3: 0x07, observed_effect: "Leitura WMID type; nenhum efeito colateral medido", risk: WmiRisk::Low, allowlist_gate: "Allowlist S32-002: apenas este par com FUN1=0xFA00", re_evidence: r"C:\Projects\xiaomi-re\report\wmi-live\WMAA-LIVE.md:34-38,105-115" },
    WmaaReadMode { name: "lots", fun2: 0x0C00, fun3: 0x02, observed_effect: "Leitura lid open type; nenhum efeito colateral medido", risk: WmiRisk::Low, allowlist_gate: "Allowlist S32-002: apenas este par com FUN1=0xFA00", re_evidence: r"C:\Projects\xiaomi-re\report\wmi-live\WMAA-LIVE.md:34-39,105-115" },
    WmaaReadMode { name: "rmts", fun2: 0x0C00, fun3: 0x03, observed_effect: "Leitura removable type; nenhum efeito colateral medido", risk: WmiRisk::Low, allowlist_gate: "Allowlist S32-002: apenas este par com FUN1=0xFA00", re_evidence: r"C:\Projects\xiaomi-re\report\wmi-live\WMAA-LIVE.md:34-40,105-115" },
    WmaaReadMode { name: "soh1", fun2: 0x1000, fun3: 0x01, observed_effect: "Leitura saúde da bateria; nenhum efeito colateral medido", risk: WmiRisk::Low, allowlist_gate: "Allowlist S32-002: apenas este par com FUN1=0xFA00", re_evidence: r"C:\Projects\xiaomi-re\report\wmi-live\WMAA-LIVE.md:34-41,105-115" },
    WmaaReadMode { name: "lonl/hbda", fun2: 0x1000, fun3: 0x02, observed_effect: "Leitura do nível LED/brilho LONL/HBDA, não limite de carga; nenhum efeito colateral medido", risk: WmiRisk::Low, allowlist_gate: "Allowlist S32-002: apenas este par com FUN1=0xFA00", re_evidence: r"C:\Projects\xiaomi-re\report\wmi-live\WMAA-LIVE.md:34-43,58-71,105-115" },
    WmaaReadMode { name: "adpw", fun2: 0x1000, fun3: 0x06, observed_effect: "Leitura potência do adaptador; nenhum efeito colateral medido", risk: WmiRisk::Low, allowlist_gate: "Allowlist S32-002: apenas este par com FUN1=0xFA00", re_evidence: r"C:\Projects\xiaomi-re\report\wmi-live\WMAA-LIVE.md:34-43,105-115" },
];

pub fn wmaa_read_mode(fun2: u16, fun3: u16) -> Option<&'static WmaaReadMode> {
    WMAA_READ_MODES
        .iter()
        .find(|mode| mode.fun2 == fun2 && mode.fun3 == fun3)
}

pub fn known_wmi_method(class_name: &str, method: &str) -> Option<&'static WmiMethodEntry> {
    WMI_METHODS
        .iter()
        .find(|entry| entry.class_name == class_name && entry.method == method)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_fourteen_methods_have_classification_and_absolute_re_evidence() {
        assert_eq!(WMI_METHODS.len(), 14);
        assert!(WMI_METHODS.iter().all(|entry| {
            !entry.class_name.is_empty()
                && !entry.method.is_empty()
                && !entry.allowlist_gate.is_empty()
                && entry
                    .re_evidence
                    .starts_with(r"C:\Projects\xiaomi-re\report\")
        }));
        assert_eq!(
            WMI_METHODS
                .iter()
                .filter(|e| e.class == WmiClass::HqWmiCommonInterface)
                .count(),
            11
        );
        assert_eq!(
            WMI_METHODS
                .iter()
                .filter(|e| e.class == WmiClass::DbiCommonInterface)
                .count(),
            2
        );
        assert_eq!(
            WMI_METHODS
                .iter()
                .filter(|e| e.class == WmiClass::MiCommonInterface)
                .count(),
            1
        );
    }

    #[test]
    fn every_hq_write_has_a_gate_and_unproven_methods_are_blocked() {
        for entry in WMI_METHODS
            .iter()
            .filter(|e| e.class == WmiClass::HqWmiCommonInterface)
        {
            assert_eq!(entry.access, WmiAccess::Write, "{}", entry.method);
            assert!(
                entry.allowlist_gate.to_ascii_lowercase().contains("gate"),
                "{}",
                entry.method
            );
        }
        for method in [
            "LoadDefaultKey",
            "ClearKey",
            "SetOOBTestMode",
            "ClearOOBTestMode",
        ] {
            assert!(known_wmi_method("HQWmiCommonInterface", method)
                .unwrap()
                .allowlist_gate
                .starts_with("Gate: bloqueado"));
        }
    }

    #[test]
    fn all_eight_wmaa_read_modes_are_allowlisted_and_unknown_pairs_rejected() {
        assert_eq!(WMAA_READ_MODES.len(), 8);
        for mode in &WMAA_READ_MODES {
            assert_eq!(
                wmaa_read_mode(mode.fun2, mode.fun3).unwrap().name,
                mode.name
            );
            assert!(mode
                .re_evidence
                .starts_with(r"C:\Projects\xiaomi-re\report\wmi-live\WMAA-LIVE.md:"));
        }
        assert!(wmaa_read_mode(0x0900, 0x00).is_none());
        assert!(wmaa_read_mode(0x0C00, 0x04).is_none());
        assert!(known_wmi_method("HQWmiCommonInterface", "ArbitraryMethod").is_none());
    }

    #[test]
    fn inventory_command_returns_only_static_method_and_mode_data() {
        let result = crate::commands::hardware::get_wmi_inventory();
        assert_eq!(result["methods"].as_array().unwrap().len(), 14);
        assert_eq!(result["wmaaReadModes"].as_array().unwrap().len(), 8);
        assert_eq!(result["methods"][0]["access"], "read_write");
    }
}
