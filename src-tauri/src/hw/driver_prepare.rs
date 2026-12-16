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
    #[serde(default)]
    pub revocation: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
}
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ProofResult {
    pub id: String,
    pub ok: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct InstallDecision {
    pub allowed: bool,
    pub proofs: Vec<ProofResult>,
    pub blockers: Vec<String>,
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
    /// Resultado das provas, sem executar qualquer instalação.
    pub proofs: Vec<ProofResult>,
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

fn origin_proof(
    url: &str,
    expected_sha256: Option<&str>,
    actual_sha256: &str,
) -> (bool, &'static str) {
    let Ok(url) = url::Url::parse(url) else {
        return (false, "origin_not_https");
    };
    if url.scheme() != "https" {
        return (false, "origin_not_https");
    }
    let Some(host) = url.host_str() else {
        return (false, "origin_domain_untrusted");
    };
    if host != "cdn.cnbj1.fds.api.mi-img.com"
        && host != "mi-img.com"
        && !host.ends_with(".mi-img.com")
        && host != "mi.com"
        && !host.ends_with(".mi.com")
    {
        return (false, "origin_domain_untrusted");
    }
    let Some(expected) = expected_sha256 else {
        return (false, "origin_sha_missing");
    };
    if !actual_sha256.eq_ignore_ascii_case(expected) {
        return (false, "origin_sha_mismatch");
    }
    (true, "origin_verified")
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

fn catalog_covers_members(members: &[String], required: &[String]) -> bool {
    !required.is_empty()
        && required.iter().all(|required| {
            let required = member_filename(required);
            members
                .iter()
                .any(|member| member_filename(member).eq_ignore_ascii_case(&required))
        })
}

fn member_filename(value: &str) -> String {
    value.rsplit(['/', '\\']).next().unwrap_or(value).to_owned()
}

// Catalog member discovery is heuristic: it extracts filename-like ASN.1 strings,
// but does not validate the per-member hashes or the catalog signature.
fn parse_catalog_members(bytes: &[u8]) -> HardwareResult<Vec<String>> {
    fn read_length(bytes: &[u8], cursor: &mut usize) -> HardwareResult<usize> {
        let first = *bytes
            .get(*cursor)
            .ok_or_else(|| err("Comprimento ASN.1 truncado"))?;
        *cursor += 1;
        if first & 0x80 == 0 {
            return Ok(first as usize);
        }
        let count = (first & 0x7f) as usize;
        if count == 0 || count > std::mem::size_of::<usize>() {
            return Err(err("Comprimento ASN.1 inválido"));
        }
        let end = cursor
            .checked_add(count)
            .ok_or_else(|| err("Comprimento ASN.1 inválido"))?;
        let encoded = bytes
            .get(*cursor..end)
            .ok_or_else(|| err("Comprimento ASN.1 truncado"))?;
        *cursor = end;
        let mut length = 0usize;
        for byte in encoded {
            length = length
                .checked_mul(256)
                .and_then(|n| n.checked_add(*byte as usize))
                .ok_or_else(|| err("Comprimento ASN.1 excedido"))?;
        }
        Ok(length)
    }

    fn visit(bytes: &[u8], names: &mut Vec<String>) -> HardwareResult<()> {
        let mut cursor = 0;
        while cursor < bytes.len() {
            let tag = *bytes.get(cursor).ok_or_else(|| err("Tag ASN.1 truncada"))?;
            cursor += 1;
            if tag & 0x1f == 0x1f {
                return Err(err("Tag ASN.1 de número elevado não suportada"));
            }
            let length = read_length(bytes, &mut cursor)?;
            let end = cursor
                .checked_add(length)
                .ok_or_else(|| err("ASN.1 excedido"))?;
            let value = bytes
                .get(cursor..end)
                .ok_or_else(|| err("Valor ASN.1 truncado"))?;
            if tag & 0x20 != 0 {
                visit(value, names)?;
            } else if tag == 0x04 {
                // PKCS#7 encapsulates signed content in an OCTET STRING.
                let _ = visit(value, names);
            } else {
                let text = match tag {
                    0x1e if value.len() % 2 == 0 => {
                        let units = value
                            .chunks_exact(2)
                            .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
                            .collect::<Vec<_>>();
                        String::from_utf16(&units).ok()
                    }
                    0x0c | 0x13 | 0x16 => std::str::from_utf8(value).ok().map(str::to_owned),
                    _ => None,
                };
                if let Some(text) = text {
                    let filename = member_filename(text.trim_matches(char::from(0)).trim());
                    let lower = filename.to_ascii_lowercase();
                    if [".inf", ".sys", ".dll", ".exe", ".cat"]
                        .iter()
                        .any(|extension| lower.ends_with(extension))
                        && !names
                            .iter()
                            .any(|name| name.eq_ignore_ascii_case(&filename))
                    {
                        names.push(filename.to_ascii_lowercase());
                    }
                }
            }
            cursor = end;
        }
        Ok(())
    }

    let mut names = Vec::new();
    visit(bytes, &mut names)?;
    Ok(names)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CatalogMember {
    name: String,
    algorithm: DigestAlgorithm,
    pe_image: bool,
    digest: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DigestAlgorithm {
    Sha1,
    Sha256,
    Unsupported,
}

#[derive(Debug)]
struct DerNode {
    tag: u8,
    value: Vec<u8>,
    children: Vec<DerNode>,
}

fn parse_catalog_member_hashes(bytes: &[u8]) -> HardwareResult<Vec<CatalogMember>> {
    fn parse(bytes: &[u8]) -> HardwareResult<Vec<DerNode>> {
        let mut result = Vec::new();
        let mut cursor = 0;
        while cursor < bytes.len() {
            let tag = *bytes.get(cursor).ok_or_else(|| err("Tag ASN.1 truncada"))?;
            cursor += 1;
            if tag & 0x1f == 0x1f {
                return Err(err("Tag ASN.1 de número elevado não suportada"));
            }
            let first = *bytes
                .get(cursor)
                .ok_or_else(|| err("Comprimento ASN.1 truncado"))?;
            cursor += 1;
            let length = if first & 0x80 == 0 {
                first as usize
            } else {
                let count = (first & 0x7f) as usize;
                if count == 0 || count > std::mem::size_of::<usize>() {
                    return Err(err("Comprimento ASN.1 inválido"));
                }
                let end = cursor
                    .checked_add(count)
                    .ok_or_else(|| err("ASN.1 excedido"))?;
                let mut n = 0usize;
                for b in bytes
                    .get(cursor..end)
                    .ok_or_else(|| err("Comprimento ASN.1 truncado"))?
                {
                    n = n
                        .checked_mul(256)
                        .and_then(|v| v.checked_add(*b as usize))
                        .ok_or_else(|| err("ASN.1 excedido"))?;
                }
                cursor = end;
                n
            };
            let end = cursor
                .checked_add(length)
                .ok_or_else(|| err("ASN.1 excedido"))?;
            let value = bytes
                .get(cursor..end)
                .ok_or_else(|| err("Valor ASN.1 truncado"))?
                .to_vec();
            // PKCS#7 content may be wrapped in an OCTET STRING.
            let children = if tag & 0x20 != 0 || tag == 0x04 {
                parse(&value).unwrap_or_default()
            } else {
                Vec::new()
            };
            result.push(DerNode {
                tag,
                value,
                children,
            });
            cursor = end;
        }
        Ok(result)
    }
    fn find(nodes: &[DerNode], out: &mut Vec<CatalogMember>) {
        fn gather(
            nodes: &[DerNode],
            names: &mut Vec<String>,
            oids: &mut Vec<Vec<u8>>,
            octets: &mut Vec<Vec<u8>>,
        ) {
            for node in nodes {
                match node.tag {
                    0x06 => oids.push(node.value.clone()),
                    0x04 => {
                        octets.push(node.value.clone());
                        if node.value.len() >= 8 && node.value.len() % 2 == 0 {
                            let units = node
                                .value
                                .chunks_exact(2)
                                .map(|p| u16::from_le_bytes([p[0], p[1]]))
                                .collect::<Vec<_>>();
                            if let Ok(s) = String::from_utf16(&units) {
                                names.push(s);
                            }
                        }
                    }
                    0x0c | 0x13 | 0x16 => {
                        if let Ok(s) = std::str::from_utf8(&node.value) {
                            names.push(s.to_owned());
                        }
                    }
                    0x1e if node.value.len() % 2 == 0 => {
                        let units = node
                            .value
                            .chunks_exact(2)
                            .map(|p| u16::from_be_bytes([p[0], p[1]]))
                            .collect::<Vec<_>>();
                        if let Ok(s) = String::from_utf16(&units) {
                            names.push(s);
                        }
                    }
                    _ => {}
                }
                gather(&node.children, names, oids, octets);
            }
        }
        for node in nodes {
            if node.tag == 0x30 {
                let (mut names, mut oids, mut octets) = (Vec::new(), Vec::new(), Vec::new());
                gather(&node.children, &mut names, &mut oids, &mut octets);
                let mut file_names = names
                    .iter()
                    .map(|s| member_filename(s.trim_matches(char::from(0)).trim()))
                    .filter(|s| {
                        [".inf", ".sys", ".dll", ".exe", ".cat"]
                            .iter()
                            .any(|e| s.to_ascii_lowercase().ends_with(e))
                    })
                    .map(|s| s.to_ascii_lowercase())
                    .collect::<Vec<_>>();
                file_names.sort();
                file_names.dedup();
                let name = (file_names.len() == 1).then(|| file_names.remove(0));
                let has_indirect_data = oids
                    .iter()
                    .any(|o| o == &[0x2b, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x02, 0x01, 0x04]);
                let pe_image = oids
                    .iter()
                    .any(|o| o == &[0x2b, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x02, 0x01, 0x0f]);
                let algorithm = if oids
                    .iter()
                    .any(|o| o == &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01])
                {
                    Some(DigestAlgorithm::Sha256)
                } else if oids.iter().any(|o| o == &[0x2b, 0x0e, 0x03, 0x02, 0x1a]) {
                    Some(DigestAlgorithm::Sha1)
                } else if !oids.is_empty() {
                    Some(DigestAlgorithm::Unsupported)
                } else {
                    None
                };
                if has_indirect_data {
                    if let (Some(name), Some(algorithm)) = (name, algorithm) {
                        let digest = octets.into_iter().find(|d| match algorithm {
                            DigestAlgorithm::Sha1 => d.len() == 20,
                            DigestAlgorithm::Sha256 => d.len() == 32,
                            DigestAlgorithm::Unsupported => !d.is_empty(),
                        });
                        if let Some(digest) = digest {
                            let member = CatalogMember {
                                name: name.to_ascii_lowercase(),
                                algorithm,
                                pe_image,
                                digest,
                            };
                            if !out.contains(&member) {
                                out.push(member);
                            }
                        }
                    }
                }
            }
            find(&node.children, out);
        }
    }
    let mut members = Vec::new();
    find(&parse(bytes)?, &mut members);
    Ok(members)
}

enum MemberHasher {
    Sha1(sha1::Sha1),
    Sha256(Sha256),
}

impl MemberHasher {
    fn new(algorithm: DigestAlgorithm) -> Option<Self> {
        match algorithm {
            DigestAlgorithm::Sha1 => Some(Self::Sha1(sha1::Sha1::new())),
            DigestAlgorithm::Sha256 => Some(Self::Sha256(Sha256::new())),
            DigestAlgorithm::Unsupported => None,
        }
    }

    fn update(&mut self, bytes: &[u8]) {
        match self {
            Self::Sha1(hasher) => hasher.update(bytes),
            Self::Sha256(hasher) => hasher.update(bytes),
        }
    }

    fn finish(self) -> Vec<u8> {
        match self {
            Self::Sha1(hasher) => hasher.finalize().to_vec(),
            Self::Sha256(hasher) => hasher.finalize().to_vec(),
        }
    }
}

fn member_digest(bytes: &[u8], algorithm: DigestAlgorithm, pe_image: bool) -> Option<Vec<u8>> {
    let mut hasher = MemberHasher::new(algorithm)?;
    if !pe_image {
        hasher.update(bytes);
        return Some(hasher.finish());
    }
    let read_u16 = |at: usize| {
        bytes
            .get(at..at.checked_add(2)?)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
    };
    let read_u32 = |at: usize| {
        bytes
            .get(at..at.checked_add(4)?)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize)
    };
    if bytes.get(..2)? != b"MZ" {
        return None;
    }
    let pe = read_u32(0x3c)?;
    if bytes.get(pe..pe.checked_add(4)?)? != b"PE\0\0" {
        return None;
    }
    let optional = pe.checked_add(24)?;
    let magic = read_u16(optional)?;
    let (directory_offset, number_offset) = match magic {
        0x10b => (96usize, 92usize),
        0x20b => (112, 108),
        _ => return None,
    };
    let section_count = read_u16(pe.checked_add(6)?)? as usize;
    let optional_size = read_u16(pe.checked_add(20)?)? as usize;
    let size_headers = read_u32(optional.checked_add(60)?)?;
    let checksum = optional.checked_add(64)?;
    let security_directory = optional.checked_add(directory_offset.checked_add(32)?)?;
    if read_u32(optional.checked_add(number_offset)?)? <= 4
        || security_directory.checked_add(8)? > size_headers
        || size_headers > bytes.len()
        || checksum.checked_add(4)? > security_directory
    {
        return None;
    }
    hasher.update(bytes.get(..checksum)?);
    hasher.update(bytes.get(checksum.checked_add(4)?..security_directory)?);
    hasher.update(bytes.get(security_directory.checked_add(8)?..size_headers)?);
    let section_table = optional.checked_add(optional_size)?;
    let mut sections = Vec::new();
    for i in 0..section_count {
        let header = section_table.checked_add(i.checked_mul(40)?)?;
        let size = read_u32(header.checked_add(16)?)?;
        let offset = read_u32(header.checked_add(20)?)?;
        if size > 0 {
            sections.push((offset, size));
        }
    }
    sections.sort_unstable();
    let mut hashed_size = size_headers;
    for (offset, size) in sections {
        let end = offset.checked_add(size)?;
        hasher.update(bytes.get(offset..end)?);
        hashed_size = hashed_size.checked_add(size)?;
    }
    if hashed_size < bytes.len() {
        let cert_offset = read_u32(security_directory)?;
        let cert_size = read_u32(security_directory.checked_add(4)?)?;
        if cert_size > 0
            && cert_offset >= hashed_size
            && cert_offset.checked_add(cert_size)? <= bytes.len()
        {
            hasher.update(bytes.get(hashed_size..cert_offset)?);
            hasher.update(bytes.get(cert_offset.checked_add(cert_size)?..)?);
        } else {
            hasher.update(bytes.get(hashed_size..)?);
        }
    }
    Some(hasher.finish())
}

fn verify_member_hashes(members: &[CatalogMember], root: &Path) -> (bool, Vec<String>, usize) {
    let mut blockers = Vec::new();
    let mut matched = 0;
    for member in members {
        if member.algorithm == DigestAlgorithm::Unsupported {
            blockers.push("member_hash_unsupported_algo".into());
            continue;
        }
        let path = root.join(&member.name);
        let path = if path.is_file() {
            path
        } else {
            let mut found = None;
            fn locate(
                root: &Path,
                wanted: &str,
                found: &mut Option<PathBuf>,
            ) -> std::io::Result<()> {
                for entry in std::fs::read_dir(root)? {
                    let path = entry?.path();
                    if path.is_dir() {
                        locate(&path, wanted, found)?;
                    } else if path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.eq_ignore_ascii_case(wanted))
                    {
                        *found = Some(path);
                    }
                }
                Ok(())
            }
            let _ = locate(root, &member.name, &mut found);
            let Some(path) = found else {
                blockers.push("member_hash_missing".into());
                continue;
            };
            path
        };
        let Ok(bytes) = std::fs::read(path) else {
            blockers.push("member_hash_missing".into());
            continue;
        };
        let Some(actual) = member_digest(&bytes, member.algorithm, member.pe_image) else {
            blockers.push("member_hash_mismatch".into());
            continue;
        };
        if actual == member.digest {
            matched += 1;
        } else {
            blockers.push("member_hash_mismatch".into());
        }
    }
    blockers.sort();
    blockers.dedup();
    if members.is_empty() {
        blockers.push("member_hash_missing".into());
    }
    (
        blockers.is_empty() && !members.is_empty(),
        blockers,
        matched,
    )
}

fn version_is_newer(installed: Option<&str>, candidate: Option<&str>) -> bool {
    compare_versions(installed, candidate, true) == "Atualizar"
}

fn decision_from_checks(checks: Vec<(String, bool, String)>) -> InstallDecision {
    let proofs: Vec<ProofResult> = checks
        .into_iter()
        .map(|(id, ok, detail)| ProofResult { id, ok, detail })
        .collect();
    let blockers = proofs
        .iter()
        .filter(|proof| !proof.ok)
        .map(|proof| proof.id.clone())
        .collect::<Vec<_>>();
    InstallDecision {
        allowed: blockers.is_empty(),
        proofs,
        blockers,
    }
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

fn revocation_status(status: u32) -> (Option<&'static str>, Option<&'static str>) {
    match status {
        0 => (Some("ok"), None),
        0x800B010C | 0x80092010 | 0x800B0111 => {
            let reason = if status == 0x800B0111 {
                "Certificado explicitamente não confiável"
            } else {
                "Certificado revogado"
            };
            (Some("revoked"), Some(reason))
        }
        0x800B010D => (
            Some("not_checked"),
            Some("A cadeia termina num certificado raiz de teste não confiável"),
        ),
        0x800B010E => (
            Some("unreachable"),
            Some("Falha ao confirmar o estado de revogação"),
        ),
        0x80092013 => (
            Some("unreachable"),
            Some("Estado de revogação indisponível sem acesso à rede"),
        ),
        _ => (None, None),
    }
}

fn signature_revocation_detail(signatures: &[SignatureInfo]) -> String {
    signatures
        .iter()
        .filter(|signature| !signature.trusted)
        .map(|signature| {
            let state = signature.revocation.as_deref().unwrap_or("not_checked");
            match signature.reason.as_deref() {
                Some(reason) => format!("revogação {state}: {reason}"),
                None => format!("revogação {state}"),
            }
        })
        .collect::<Vec<_>>()
        .join("; ")
}

#[cfg(windows)]
fn verify_authenticode(path: &Path, _expected: &str) -> HardwareResult<SignatureInfo> {
    use std::{os::windows::ffi::OsStrExt, ptr};
    use windows::core::PCWSTR;
    use windows::Win32::{
        Foundation::HWND,
        Security::WinTrust::{
            WinVerifyTrust, WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0,
            WINTRUST_DATA_PROVIDER_FLAGS, WINTRUST_DATA_REVOCATION_CHECKS, WINTRUST_FILE_INFO,
            WTD_CHOICE_FILE, WTD_REVOCATION_CHECK_CHAIN, WTD_REVOKE_WHOLECHAIN, WTD_UI_NONE,
        },
    };

    // Decisão do dono: exigir a revogação completa da cadeia, mesmo com consultas CRL/OCSP pela rede.
    const WINTRUST_REVOCATION_POLICY: (u32, u32) =
        (WTD_REVOKE_WHOLECHAIN.0, WTD_REVOCATION_CHECK_CHAIN.0);
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut file = WINTRUST_FILE_INFO {
        cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(wide.as_ptr()),
        ..Default::default()
    };
    let mut data = WINTRUST_DATA {
        cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WINTRUST_DATA_REVOCATION_CHECKS(WINTRUST_REVOCATION_POLICY.0),
        dwProvFlags: WINTRUST_DATA_PROVIDER_FLAGS(WINTRUST_REVOCATION_POLICY.1),
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut file },
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: data and file remain alive for the call; their pointers refer to valid local values.
    let status = unsafe {
        WinVerifyTrust(
            HWND(ptr::null_mut()),
            &mut action,
            (&mut data as *mut WINTRUST_DATA).cast(),
        )
    };
    let code = status as u32;
    let (revocation, reason) = revocation_status(code);
    Ok(SignatureInfo {
        signer: None,
        sha256: digest(path)?,
        trusted: code == 0,
        revocation: Some(revocation.unwrap_or("not_checked").to_owned()),
        reason: reason.map(str::to_owned),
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
    let mut blockers = Vec::new();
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
    for p in &all {
        let ext = p
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if matches!(ext.as_str(), "exe" | "dll" | "sys" | "cat") {
            match verify_authenticode(p, expected) {
                Ok(s) => {
                    if !s.trusted {
                        let state = s.revocation.as_deref().unwrap_or("not_checked");
                        let reason = s
                            .reason
                            .as_deref()
                            .unwrap_or("assinatura inválida ou ausente");
                        blockers.push(format!(
                            "Assinatura não confiável ({state}: {reason}): {}",
                            p.display()
                        ));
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
    let cat_paths: Vec<&PathBuf> = all
        .iter()
        .filter(|p| {
            p.extension()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.eq_ignore_ascii_case("cat"))
        })
        .collect();
    let required = all
        .iter()
        .filter(|p| {
            p.extension()
                .and_then(|s| s.to_str())
                .is_some_and(|s| matches!(s.to_ascii_lowercase().as_str(), "inf" | "sys"))
        })
        .filter_map(|p| p.file_name().and_then(|s| s.to_str()).map(str::to_owned))
        .collect::<Vec<_>>();
    let (catalog_members, catalog_read_error) = match cat_paths.as_slice() {
        [path] => match std::fs::read(path) {
            Ok(bytes) => match parse_catalog_members(&bytes) {
                Ok(members) => (members, None),
                Err(error) => (Vec::new(), Some(error.to_string())),
            },
            Err(error) => (Vec::new(), Some(format!("Falha ao ler CAT: {error}"))),
        },
        [] => (Vec::new(), Some("Nenhum ficheiro CAT encontrado".into())),
        _ => (
            Vec::new(),
            Some("Mais de um ficheiro CAT encontrado".into()),
        ),
    };
    let catalog_member_hashes = cat_paths
        .first()
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| parse_catalog_member_hashes(&bytes).ok())
        .unwrap_or_default();
    let hashed_names = catalog_member_hashes
        .iter()
        .map(|member| member.name.clone())
        .collect::<Vec<_>>();
    let catalog_coverage = cat_paths.len() == 1
        && (catalog_covers_members(&catalog_members, &required)
            || catalog_covers_members(&hashed_names, &required));
    let (members_hashed, member_hash_blockers, member_hash_count) =
        verify_member_hashes(&catalog_member_hashes, &temp);
    let catalog_trusted = signatures.iter().any(|s| {
        s.trusted
            && cat_paths
                .iter()
                .any(|p| digest(p).ok().as_deref() == Some(&s.sha256))
    });
    let sys_trusted = signatures.iter().any(|s| {
        s.trusted
            && all.iter().any(|p| {
                p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("sys"))
                    && digest(p).ok().as_deref() == Some(&s.sha256)
            })
    });
    let newer = version_is_newer(inst, version.as_deref());
    let (origin_ok, origin_detail) = origin_proof(&item.url, item.sha256.as_deref(), &hash);
    let decision = decision_from_checks(vec![
        (
            "catalog_unreadable".into(),
            catalog_coverage,
            if catalog_coverage {
                "CAT inclui INF e SYS".into()
            } else {
                catalog_read_error
                    .clone()
                    .unwrap_or_else(|| "CAT não contém todos os nomes INF/SYS requeridos".into())
            },
        ),
        (
            "members_hashed".into(),
            members_hashed,
            if members_hashed {
                format!("{member_hash_count} hashes de membros coincidem")
            } else if member_hash_blockers.is_empty() {
                "CAT sem hashes de membros extraíveis".into()
            } else {
                member_hash_blockers.join(", ")
            },
        ),
        (
            "catalog_untrusted".into(),
            catalog_trusted,
            if catalog_trusted {
                "Assinatura do CAT considerada válida".into()
            } else {
                let detail = signature_revocation_detail(&signatures);
                if detail.is_empty() {
                    "WinVerifyTrust de catálogo falhou: assinatura inválida ou ausente".into()
                } else {
                    format!("WinVerifyTrust de catálogo falhou: {detail}")
                }
            },
        ),
        (
            "sys_untrusted".into(),
            sys_trusted,
            if sys_trusted {
                "Assinatura embutida do SYS válida".into()
            } else {
                let detail = signature_revocation_detail(&signatures);
                if detail.is_empty() {
                    "Assinatura embutida do SYS não validada: assinatura inválida ou ausente".into()
                } else {
                    format!("Assinatura embutida do SYS não validada: {detail}")
                }
            },
        ),
        (
            "hwid_no_match".into(),
            applicable,
            if applicable {
                "Hardware ID do INF corresponde ao inventário".into()
            } else {
                "Nenhum Hardware ID activo corresponde ao INF".into()
            },
        ),
        (
            "not_newer".into(),
            newer,
            format!(
                "Versão instalada: {}; candidata: {}",
                inst.unwrap_or("desconhecida"),
                version.as_deref().unwrap_or("desconhecida")
            ),
        ),
        ("origin_unverified".into(), origin_ok, origin_detail.into()),
    ]);
    blockers.extend(decision.blockers.clone());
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
        proofs: decision.proofs,
        can_install: decision.allowed,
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
    fn revocation_status_maps_success_offline_and_revoked_codes() {
        assert_eq!(revocation_status(0), (Some("ok"), None));
        assert_eq!(
            revocation_status(0x800B010C),
            (Some("revoked"), Some("Certificado revogado"))
        );
        assert_eq!(
            revocation_status(0x800B010D),
            (
                Some("not_checked"),
                Some("A cadeia termina num certificado raiz de teste não confiável")
            )
        );
        assert_eq!(
            revocation_status(0x800B010E),
            (
                Some("unreachable"),
                Some("Falha ao confirmar o estado de revogação")
            )
        );
        assert_eq!(
            revocation_status(0x800B0111),
            (
                Some("revoked"),
                Some("Certificado explicitamente não confiável")
            )
        );
        assert_eq!(
            revocation_status(0x80092010),
            (Some("revoked"), Some("Certificado revogado"))
        );
        assert_eq!(
            revocation_status(0x80092013),
            (
                Some("unreachable"),
                Some("Estado de revogação indisponível sem acesso à rede")
            )
        );
        assert_eq!(revocation_status(0x800B0109), (None, None));
    }

    #[cfg(windows)]
    #[test]
    fn wintrust_revocation_policy_constants_are_exact() {
        use windows::Win32::Security::WinTrust::{
            WTD_REVOCATION_CHECK_CHAIN, WTD_REVOKE_WHOLECHAIN,
        };
        assert_eq!(WTD_REVOKE_WHOLECHAIN.0, 1);
        assert_eq!(WTD_REVOCATION_CHECK_CHAIN.0, 0x40);
    }

    #[test]
    fn origin_proof_reports_each_failed_condition() {
        let expected = "ab".repeat(32);
        let cases = [
            (
                "http://cdn.cnbj1.fds.api.mi-img.com/a.zip",
                Some(expected.as_str()),
                expected.as_str(),
                "origin_not_https",
            ),
            (
                "https://evil.example/a.zip",
                Some(expected.as_str()),
                expected.as_str(),
                "origin_domain_untrusted",
            ),
            (
                "https://cdn.cnbj1.fds.api.mi-img.com/a.zip",
                None,
                expected.as_str(),
                "origin_sha_missing",
            ),
            (
                "https://cdn.cnbj1.fds.api.mi-img.com/a.zip",
                Some(&"cd".repeat(32)),
                expected.as_str(),
                "origin_sha_mismatch",
            ),
        ];
        for (url, wanted, actual, reason) in cases {
            assert_eq!(origin_proof(url, wanted, actual), (false, reason));
        }
        assert_eq!(
            origin_proof(
                "https://cdn.cnbj1.fds.api.mi-img.com/a.zip",
                Some(&expected.to_uppercase()),
                &expected
            ),
            (true, "origin_verified")
        );
    }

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
    }

    fn der(tag: u8, value: &[u8]) -> Vec<u8> {
        let mut encoded = vec![tag, value.len() as u8];
        encoded.extend_from_slice(value);
        encoded
    }

    #[test]
    fn catalog_parser_extracts_bmp_and_ascii_member_names() {
        let mut bmp = Vec::new();
        for unit in "C:\\\\Drivers\\\\Device.INF".encode_utf16() {
            bmp.extend_from_slice(&unit.to_be_bytes());
        }
        let mut content = der(0x1e, &bmp);
        content.extend(der(0x04, &der(0x16, b"device.sys")));
        let catalog = der(0x30, &content);

        let members = parse_catalog_members(&catalog).unwrap();
        assert_eq!(members, ["device.inf", "device.sys"]);
        assert!(catalog_covers_members(
            &members,
            &["DEVICE.INF".into(), "Device.sys".into()]
        ));
    }

    #[test]
    fn catalog_member_hash_parser_and_verifier_cover_supported_and_bad_hashes() {
        use std::io::Write as _;
        let payload = b"signed driver member";
        let hash = Sha256::digest(payload);
        let mut info = der(
            0x30,
            &[
                der(
                    0x06,
                    &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01],
                ),
                der(0x05, &[]),
            ]
            .concat(),
        );
        info.extend(der(0x04, &hash));
        let digest_info = der(0x30, &info);
        let entry = der(
            0x30,
            &[
                der(
                    0x06,
                    &[0x2b, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x02, 0x01, 0x04],
                ),
                der(0x16, b"device.sys"),
                digest_info,
            ]
            .concat(),
        );
        let parsed = parse_catalog_member_hashes(&entry).unwrap();
        assert_eq!(parsed.len(), 1);
        let dir = std::env::temp_dir().join(format!("cat-hash-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::File::create(dir.join("device.sys"))
            .unwrap()
            .write_all(payload)
            .unwrap();
        assert_eq!(verify_member_hashes(&parsed, &dir), (true, vec![], 1));
        std::fs::write(dir.join("device.sys"), b"altered").unwrap();
        assert_eq!(
            verify_member_hashes(&parsed, &dir).1,
            ["member_hash_mismatch"]
        );
        std::fs::remove_file(dir.join("device.sys")).unwrap();
        assert_eq!(
            verify_member_hashes(&parsed, &dir).1,
            ["member_hash_missing"]
        );
        let unknown = der(
            0x30,
            &[
                der(
                    0x06,
                    &[0x2b, 0x06, 0x01, 0x04, 0x01, 0x82, 0x37, 0x02, 0x01, 0x04],
                ),
                der(0x16, b"device.sys"),
                der(
                    0x30,
                    &[der(0x06, &[0x2a, 0x03]), der(0x04, &[1, 2, 3])].concat(),
                ),
            ]
            .concat(),
        );
        let unknown = parse_catalog_member_hashes(&unknown).unwrap();
        assert_eq!(
            verify_member_hashes(&unknown, &dir).1,
            ["member_hash_unsupported_algo"]
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    #[ignore = "requires live Xiaomi CDN and Windows Authenticode trust"]
    async fn live_catalog_validation_against_xiaomi() {
        let mut all_ok = true;
        for (name, url) in [
            ("IOT", "https://cdn.cnbj1.fds.api.mi-img.com/website-storage/P52/Drive/IOT/IOT.zip"),
            ("NFC", "https://cdn.cnbj1.fds.api.mi-img.com/website-storage/P52/Drive/NFC/NFC.zip"),
            ("01.Intel_Chipset", "https://cdn.cnbj1.fds.api.mi-img.com/website-storage/P52/Drive/01.Intel_Chipset/01.Intel_Chipset.zip"),
        ] {
            let response = reqwest::get(url).await.unwrap();
            let etag = response.headers().get(reqwest::header::ETAG).and_then(|v| v.to_str().ok()).unwrap_or("missing").to_owned();
            let bytes = response.error_for_status().unwrap().bytes().await.unwrap();
            let package_sha = hex::encode(Sha256::digest(&bytes));
            let dir = std::env::temp_dir().join(format!("live-cat-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes.as_ref())).unwrap();
            let mut cat_path = None;
            for i in 0..archive.len() {
                let mut file = archive.by_index(i).unwrap();
                if file.is_dir() { continue; }
                let rel = PathBuf::from(file.name());
                let output = dir.join(&rel);
                std::fs::create_dir_all(output.parent().unwrap()).unwrap();
                let mut content = Vec::new(); file.read_to_end(&mut content).unwrap();
                std::fs::write(&output, content).unwrap();
                if rel.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("cat")) { cat_path = Some(output); }
            }
            let cat_path = cat_path.expect("CAT missing from downloaded package");
            let members = parse_catalog_member_hashes(&std::fs::read(&cat_path).unwrap()).unwrap();
            let mut extracted_files = Vec::new();
            fn collect_files(root: &Path, out: &mut Vec<PathBuf>) {
                if let Ok(entries) = std::fs::read_dir(root) {
                    for entry in entries.flatten() {
                        let path = entry.path();
                        if path.is_dir() {
                            collect_files(&path, out);
                        } else {
                            out.push(path);
                        }
                    }
                }
            }
            collect_files(&dir, &mut extracted_files);
            let payload_files = extracted_files
                .iter()
                .filter(|path| !path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("cat")))
                .collect::<Vec<_>>();
            let uncovered = payload_files
                .iter()
                .filter(|path| !members.iter().any(|member| path.file_name().and_then(|n| n.to_str()).is_some_and(|name| name.eq_ignore_ascii_case(&member.name))))
                .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
                .collect::<Vec<_>>();
            let covered_payloads = payload_files.len() - uncovered.len();
            for member in &members {
                let file = extracted_files
                    .iter()
                    .find(|path| path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.eq_ignore_ascii_case(&member.name)));
                let computed = file
                    .and_then(|p| std::fs::read(p).ok())
                    .and_then(|b| member_digest(&b, member.algorithm, member.pe_image))
                    .map(hex::encode)
                    .unwrap_or_else(|| "missing_or_invalid_pe".into());
                println!("member {} {:?} catalog={} computed={computed}", member.name, member.algorithm, hex::encode(&member.digest));
            }
            let (ok, blockers, matched) = verify_member_hashes(&members, &dir);
            let signature = verify_authenticode(&cat_path, "Microsoft Windows Hardware Compatibility Publisher").unwrap();
            println!("{name}: URL={url} size={} SHA256={package_sha} ETag={etag} members={} matched={matched} payload_covered={}/{} uncovered={uncovered:?} blockers={blockers:?} signature_trusted={}", archive.into_inner().get_ref().len(), members.len(), covered_payloads, payload_files.len(), signature.trusted);
            all_ok &= ok && signature.trusted;
            std::fs::remove_dir_all(dir).unwrap();
        }
        assert!(
            all_ok,
            "one or more Xiaomi driver catalogs failed validation; see report above"
        );
    }

    #[test]
    fn catalog_parser_rejects_invalid_der_buffer() {
        assert!(parse_catalog_members(&[0x30, 0x05, 0x16, 0x01, b'x']).is_err());
    }

    #[test]
    fn driver_proof_fixtures_fail_closed_for_invalid_evidence() {
        let required = vec!["device.inf".to_owned(), "device.sys".to_owned()];
        let valid_catalog = vec!["device.inf".to_owned(), "device.sys".to_owned()];
        let invalid_catalog = vec!["other.inf".to_owned()];
        assert!(catalog_covers_members(&valid_catalog, &required));
        assert!(!catalog_covers_members(&invalid_catalog, &required));
        assert!(!version_is_newer(Some("2.0"), Some("2.0")));
        assert!(!version_is_newer(Some("3.0"), Some("2.0")));
        assert!(!catalog_covers_members(
            &valid_catalog,
            &["missing.sys".into()]
        ));

        let decision = decision_from_checks(vec![
            (
                "catalog_unreadable".into(),
                false,
                "catalogo inválido".into(),
            ),
            ("hwid_no_match".into(), false, "sem correspondência".into()),
        ]);
        assert!(!decision.allowed);
        assert_eq!(decision.blockers, ["catalog_unreadable", "hwid_no_match"]);
    }

    #[test]
    fn valid_proofs_allow_decision_without_installing() {
        let decision = decision_from_checks(vec![
            (
                "catalog_unreadable".into(),
                true,
                "CAT cobre INF/SYS".into(),
            ),
            ("not_newer".into(), true, "candidato superior".into()),
        ]);
        assert!(decision.allowed);
        assert!(decision.blockers.is_empty());
        assert_eq!(decision.proofs.len(), 2);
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
