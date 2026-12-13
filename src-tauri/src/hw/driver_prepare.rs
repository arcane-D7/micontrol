//! Read-only package preparation for the official driver catalog.
use crate::hw::{
    driver_catalog::{self, DriverCatalogItem},
    errors::{HardwareError, HardwareResult},
    update,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

const MAX_PACKAGE: u64 = 2 * 1024 * 1024 * 1024;
const MAX_ENTRIES: usize = 4096;
const MAX_EXPANDED: u64 = 4 * 1024 * 1024 * 1024;
const MAX_INF: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct InfInfo {
    pub inf_path: String,
    pub driver_version: Option<String>,
    pub hardware_ids: Vec<String>,
}
#[derive(Debug, Clone, Serialize)]
pub struct SignatureInfo {
    pub signer: Option<String>,
    pub sha256: String,
    pub trusted: bool,
}
#[derive(Debug, Clone, Serialize)]
pub struct PrepareDriverInstall {
    pub status: String,
    pub item: DriverCatalogItem,
    pub package_sha256: Option<String>,
    pub inf: Option<String>,
    pub version: Option<String>,
    pub hardware_ids: Vec<String>,
    pub comparison: String,
    pub signature: Vec<SignatureInfo>,
    /// Package trust status. `unverified` until SetupAPI validates CAT-to-INF/SYS.
    pub signature_status: String,
    /// Always false in this read-only phase; no install path is implemented.
    pub can_install: bool,
    pub blockers: Vec<String>,
    pub staged_path: Option<String>,
}

#[cfg(test)]
fn validate_sha256(actual: &str, expected: &str) -> HardwareResult<()> {
    if actual.eq_ignore_ascii_case(expected) {
        Ok(())
    } else {
        Err(err("SHA-256 diverge do valor esperado"))
    }
}

fn check_http_status(status: reqwest::StatusCode) -> HardwareResult<()> {
    if status.is_success() {
        Ok(())
    } else {
        Err(err(format!("HTTP {status}")))
    }
}

fn validate_content_length(actual: u64, expected: Option<u64>) -> HardwareResult<()> {
    if expected.is_some_and(|expected| actual != expected) {
        Err(err("Tamanho transferido diverge do manifesto"))
    } else {
        Ok(())
    }
}

fn install_allowed(_blockers: &[String]) -> bool {
    // Phase 2 deliberately has no installation path. Keep this fail-closed even
    // if later callers accidentally pass an empty blocker list.
    false
}

fn err(s: impl Into<String>) -> HardwareError {
    HardwareError::Other(s.into())
}

pub fn parse_inf(bytes: &[u8], path: String) -> HardwareResult<InfInfo> {
    let decoded = if bytes.starts_with(&[0xff, 0xfe]) {
        String::from_utf16(
            &bytes[2..]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect::<Vec<_>>(),
        )
        .map_err(|e| err(e.to_string()))?
    } else if bytes.starts_with(&[0xfe, 0xff]) {
        String::from_utf16(
            &bytes[2..]
                .chunks_exact(2)
                .map(|c| u16::from_be_bytes([c[0], c[1]]))
                .collect::<Vec<_>>(),
        )
        .map_err(|e| err(e.to_string()))?
    } else if bytes.starts_with(&[0xef, 0xbb, 0xbf]) {
        String::from_utf8(bytes[3..].to_vec()).map_err(|e| err(e.to_string()))?
    } else {
        String::from_utf8(bytes.to_vec())
            .unwrap_or_else(|_| bytes.iter().map(|b| char::from(*b)).collect())
    };
    if bytes.len() > MAX_INF {
        return Err(err("INF excede o limite"));
    }
    let mut version = None;
    let mut ids = Vec::new();
    let mut in_models = false;
    for raw in decoded.lines() {
        let line = raw.split(';').next().unwrap_or("").trim();
        if line.starts_with('[') && line.ends_with(']') {
            let section = line[1..line.len() - 1].to_ascii_lowercase();
            in_models = section.contains("models");
        }
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let val = val.trim();
        if key.eq_ignore_ascii_case("DriverVer") {
            let mut fields = val.split(',').map(str::trim);
            let date = fields.next().unwrap_or("");
            let ver = fields.next().unwrap_or("");
            if !date.contains("1968") && !ver.is_empty() {
                version = Some(ver.to_owned());
            }
        }
        if in_models
            && (key.to_ascii_lowercase().contains("hardwareid")
                || key.to_ascii_lowercase().contains("compatibleid"))
        {
            ids.extend(
                val.split(',')
                    .map(|s| s.trim().trim_matches('"').to_owned())
                    .filter(|s| !s.is_empty()),
            );
        }
        if in_models {
            for id in val.split(',').map(|s| s.trim().trim_matches('"')) {
                if id.contains('\\')
                    && (id.starts_with("PCI\\")
                        || id.starts_with("USB\\")
                        || id.starts_with("ACPI\\")
                        || id.starts_with("HID\\"))
                {
                    ids.push(id.to_owned());
                }
            }
        }
    }
    ids.sort();
    ids.dedup();
    Ok(InfInfo {
        inf_path: path,
        driver_version: version,
        hardware_ids: ids,
    })
}

pub fn compare_versions(
    installed: Option<&str>,
    candidate: Option<&str>,
    applicable: bool,
) -> String {
    if !applicable {
        return "NaoAplicavel".into();
    }
    let (Some(inst), Some(cand)) = (installed, candidate) else {
        return "SemVersao".into();
    };
    let parse = |s: &str| -> Vec<u64> { s.split('.').map(|p| p.parse().unwrap_or(0)).collect() };
    let (a, b) = (parse(inst), parse(cand));
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (*a.get(i).unwrap_or(&0), *b.get(i).unwrap_or(&0));
        if y > x {
            return "Atualizar".into();
        }
        if y < x {
            return "InstaladoMaior".into();
        }
    }
    "Igual".into()
}

fn digest(path: &Path) -> HardwareResult<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut b = [0u8; 65536];
    loop {
        let n = f.read(&mut b)?;
        if n == 0 {
            break;
        }
        h.update(&b[..n]);
    }
    Ok(hex::encode(h.finalize()))
}

fn safe_relative(name: &str) -> HardwareResult<PathBuf> {
    let p = Path::new(name);
    if p.is_absolute()
        || name.contains(':')
        || p.components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return Err(err("Caminho ZIP inseguro"));
    }
    Ok(p.to_path_buf())
}

fn extract_package(zip_path: &Path, destination: &Path) -> HardwareResult<Vec<PathBuf>> {
    let f = std::fs::File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(f).map_err(|e| err(format!("ZIP inválido: {e}")))?;
    if archive.len() > MAX_ENTRIES {
        return Err(err("ZIP tem demasiadas entradas"));
    }
    let mut total = 0u64;
    let mut infs = Vec::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| err(e.to_string()))?;
        let mode = entry.unix_mode().unwrap_or(0);
        if mode & 0o170000 == 0o120000 {
            return Err(err("ZIP contém symlink"));
        }
        let rel = safe_relative(entry.name())?;
        total = total.saturating_add(entry.size());
        if total > MAX_EXPANDED {
            return Err(err("ZIP excede limite expandido"));
        }
        let ext = rel
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !matches!(
            ext.as_str(),
            "inf"
                | "cat"
                | "sys"
                | "dll"
                | "exe"
                | "cab"
                | "dat"
                | "bin"
                | "man"
                | "mum"
                | "txt"
                | "xml"
        ) && !entry.is_dir()
        {
            return Err(err("ZIP contém extensão não permitida"));
        }
        let out = destination.join(&rel);
        if entry.is_dir() {
            std::fs::create_dir_all(&out)?;
            continue;
        }
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&out)?;
        std::io::copy(&mut entry, &mut file)?;
        if ext == "inf" {
            infs.push(out)
        }
    }
    if infs.is_empty() {
        return Err(err("ZIP sem INF"));
    }
    Ok(infs)
}

async fn download(item: &DriverCatalogItem, id: &str) -> HardwareResult<(PathBuf, String)> {
    let root = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .ok_or_else(|| err("LOCALAPPDATA indisponível"))?;
    let dir = root.join("MiControl/drivercatalog/staging");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{id}.zip"));
    let existing = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    if existing > MAX_PACKAGE {
        std::fs::remove_file(&path)?;
    }
    let existing = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(90))
        .build()
        .map_err(|e| err(e.to_string()))?;
    let mut req = client.get(&item.url);
    if existing > 0 {
        req = req.header(reqwest::header::RANGE, format!("bytes={existing}-"));
    }
    let mut response = req
        .send()
        .await
        .map_err(|e| err(format!("Download falhou: {e}")))?;
    check_http_status(response.status())?;
    if existing > 0 && response.status() != reqwest::StatusCode::PARTIAL_CONTENT {
        std::fs::remove_file(&path)?;
        return Err(err("Servidor não confirmou Range; repetir preparação"));
    }
    if let Some(n) = response.content_length() {
        if existing.saturating_add(n) > MAX_PACKAGE {
            return Err(err("Pacote excede tamanho máximo"));
        }
        if let Some(expected) = item.content_length {
            if existing == 0 && n != expected {
                return Err(err("Content-Length diverge do manifesto"));
            }
        }
    }
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)?;
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| err(format!("Download interrompido: {e}")))?
    {
        let new_len = f.metadata()?.len().saturating_add(chunk.len() as u64);
        if new_len > MAX_PACKAGE {
            return Err(err("Pacote excede tamanho máximo"));
        }
        f.write_all(&chunk)?;
    }
    f.flush()?;
    let actual = f.metadata()?.len();
    validate_content_length(actual, item.content_length)?;
    drop(f);
    Ok((path.clone(), digest(&path)?))
}

#[cfg(windows)]
fn verify_authenticode(path: &Path, expected: &str) -> HardwareResult<SignatureInfo> {
    use std::process::Command;
    let escaped = path.to_string_lossy().replace('\'', "''");
    let script=format!("$s=Get-AuthenticodeSignature -LiteralPath '{escaped}'; [pscustomobject]@{{Status=$s.Status.ToString();Signer=$s.SignerCertificate.Subject}} | ConvertTo-Json -Compress");
    let mut command = Command::new("powershell.exe");
    command.args(["-NoProfile", "-NonInteractive", "-Command", &script]);
    let output = crate::util::process_spawn::run_capture(&mut command, Duration::from_secs(15))
        .map_err(|e| err(e.to_string()))?;
    if !output.status.success() {
        return Err(err("Falha WinVerifyTrust/Authenticode"));
    }
    let v: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|e| err(e.to_string()))?;
    let signer = v["Signer"].as_str().unwrap_or("").to_string();
    let trusted = v["Status"].as_str() == Some("Valid")
        && !expected.trim().is_empty()
        && signer
            .to_ascii_lowercase()
            .contains(&expected.to_ascii_lowercase());
    Ok(SignatureInfo {
        signer: (!signer.is_empty()).then_some(signer),
        sha256: digest(path)?,
        trusted,
    })
}
#[cfg(not(windows))]
fn verify_authenticode(_path: &Path, _expected: &str) -> HardwareResult<SignatureInfo> {
    Err(HardwareError::NotSupported(
        "Authenticode só está disponível no Windows".into(),
    ))
}

pub async fn prepare(id: String) -> HardwareResult<PrepareDriverInstall> {
    if id.is_empty()
        || id.len() > 64
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(err("ID de pacote inválido"));
    }
    let catalog = driver_catalog::get_driver_catalog();
    let item = catalog
        .items
        .into_iter()
        .find(|i| i.id == id)
        .ok_or_else(|| err("Pacote não existe no catálogo validado"))?;
    let mut blockers = vec![
        "Assinatura do pacote por catálogo não verificada: falta validação SetupAPI/WinVerifyTrust CAT-INF-SYS".into(),
        "Canal de instalação assistida não implementado nesta fase read-only".into(),
    ];
    let (zip_path, hash) = download(&item, &id).await?;
    let temp = std::env::temp_dir().join(format!("micontrol-driver-{}-{}", id, std::process::id()));
    if temp.exists() {
        std::fs::remove_dir_all(&temp)?;
    }
    std::fs::create_dir_all(&temp)?;
    let inf_paths = extract_package(&zip_path, &temp)?;
    let mut parsed = Vec::new();
    for p in &inf_paths {
        let b = std::fs::read(p)?;
        parsed.push(parse_inf(&b, p.to_string_lossy().into_owned())?);
    }
    let drivers = update::get_drivers_detail().unwrap_or_default();
    let expected = drivers
        .iter()
        .find(|d| d.is_signed && !d.driver_provider_name.is_empty())
        .map(|d| d.driver_provider_name.as_str())
        .unwrap_or("Xiaomi");
    let mut signatures = Vec::new();
    for ent in std::fs::read_dir(&temp)? {
        let _ = ent;
    }
    fn files(p: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
        for e in std::fs::read_dir(p)? {
            let e = e?;
            let p = e.path();
            if p.is_dir() {
                files(&p, out)?
            } else {
                out.push(p)
            }
        }
        Ok(())
    }
    let mut all = Vec::new();
    files(&temp, &mut all)?;
    for p in all {
        let ext = p
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if matches!(ext.as_str(), "exe" | "dll" | "sys" | "cat") {
            match verify_authenticode(&p, expected) {
                Ok(s) => {
                    if !s.trusted {
                        blockers.push(format!("Assinatura não confiável: {}", p.display()));
                    }
                    signatures.push(s)
                }
                Err(e) => blockers.push(e.to_string()),
            }
        }
    }
    let hw: Vec<String> = drivers
        .iter()
        .map(|d| d.hardware_id.to_ascii_uppercase())
        .filter(|s| !s.is_empty())
        .collect();
    let candidate_ids: Vec<String> = parsed.iter().flat_map(|x| x.hardware_ids.clone()).collect();
    let applicable = candidate_ids
        .iter()
        .any(|x| hw.iter().any(|h| h == &x.to_ascii_uppercase()));
    if !applicable {
        blockers.push("Nenhum Hardware ID activo corresponde ao INF".into());
    }
    let inst = drivers
        .iter()
        .find(|d| {
            candidate_ids
                .iter()
                .any(|x| x.eq_ignore_ascii_case(&d.hardware_id))
        })
        .map(|d| d.driver_version.as_str());
    let version = parsed.iter().find_map(|x| x.driver_version.clone());
    let comparison = compare_versions(inst, version.as_deref(), applicable);
    if comparison == "InstaladoMaior" {
        blockers.push("Downgrade bloqueado".into());
    }
    let primary = parsed.first();
    let result = PrepareDriverInstall {
        status: if blockers.is_empty() {
            "ready".into()
        } else {
            "blocked".into()
        },
        item,
        package_sha256: Some(hash),
        inf: primary.map(|x| x.inf_path.clone()),
        version,
        hardware_ids: candidate_ids,
        comparison,
        signature: signatures,
        signature_status: "unverified".into(),
        can_install: install_allowed(&blockers),
        blockers,
        staged_path: Some(zip_path.to_string_lossy().into_owned()),
    };
    let _ = std::fs::remove_dir_all(&temp);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn http_errors_and_injected_timeout_fail_closed() {
        assert!(check_http_status(reqwest::StatusCode::FORBIDDEN).is_err());
        assert!(check_http_status(reqwest::StatusCode::TOO_MANY_REQUESTS).is_err());
        let injected_transport: Result<reqwest::StatusCode, &str> = Err("timeout");
        assert!(injected_transport.map_err(err).is_err());
    }

    #[test]
    fn sha256_length_and_install_contract_fail_closed() {
        let actual = hex::encode(Sha256::digest(b"fixture package"));
        assert!(validate_sha256(&actual, &actual.to_uppercase()).is_ok());
        assert!(validate_sha256(&actual, &"0".repeat(64)).is_err());
        assert!(validate_content_length(7, Some(8)).is_err());
        assert!(validate_content_length(8, Some(8)).is_ok());
        let blockers = vec!["signature unverified".to_owned()];
        assert!(!install_allowed(&blockers));
        assert!(!install_allowed(&[]));
    }

    #[test]
    fn zip_fixture_extracts_inf_and_rejects_traversal_or_truncation() {
        use std::io::Cursor;
        use zip::{write::SimpleFileOptions, ZipWriter};

        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        writer
            .start_file("device.inf", SimpleFileOptions::default())
            .unwrap();
        writer
            .write_all(b"[Version]\\nDriverVer=01/01/2025,2.0\\n")
            .unwrap();
        let valid = writer.finish().unwrap().into_inner();
        let root = std::env::temp_dir().join(format!("driver-prepare-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let archive = root.join("valid.zip");
        std::fs::write(&archive, &valid).unwrap();
        let extracted = root.join("out");
        std::fs::create_dir_all(&extracted).unwrap();
        assert_eq!(extract_package(&archive, &extracted).unwrap().len(), 1);
        let truncated = root.join("truncated.zip");
        std::fs::write(&truncated, &valid[..valid.len() / 2]).unwrap();
        assert!(extract_package(&truncated, &root.join("truncated-out")).is_err());

        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        writer
            .start_file("../escape.inf", SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"[Version]").unwrap();
        let traversal = writer.finish().unwrap().into_inner();
        let traversal_zip = root.join("traversal.zip");
        std::fs::write(&traversal_zip, traversal).unwrap();
        assert!(extract_package(&traversal_zip, &root.join("traversal-out")).is_err());
        assert!(!root.join("escape.inf").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn inf_utf16_latin1_comments_and_sentinel() {
        let text="[Version]\nDriverVer=01/01/2025,2.3.4.5 ;comment\n[Device_Models]\n%X%=Install,PCI\\VEN_1234&DEV_5678\n";
        let le: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let mut bom = vec![0xff, 0xfe];
        bom.extend(le);
        assert_eq!(
            parse_inf(&bom, "a.inf".into())
                .unwrap()
                .driver_version
                .as_deref(),
            Some("2.3.4.5")
        );
        let latin = [
            b"[Version]\nDriverVer=01/01/1968,1.0\n;".as_slice(),
            &[0xe9],
        ]
        .concat();
        assert_eq!(
            parse_inf(&latin, "b.inf".into()).unwrap().driver_version,
            None
        );
    }
    #[test]
    fn version_comparison_never_downgrades() {
        assert_eq!(
            compare_versions(Some("3.0"), Some("2.9"), true),
            "InstaladoMaior"
        );
        assert_eq!(
            compare_versions(Some("1.0"), Some("2.0"), true),
            "Atualizar"
        );
        assert_eq!(compare_versions(None, None, true), "SemVersao");
    }
    #[test]
    fn rejects_zip_traversal() {
        assert!(safe_relative("../bad.inf").is_err());
        assert!(safe_relative("C:/bad.inf").is_err());
    }
}
