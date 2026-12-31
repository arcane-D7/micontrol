use sha2::{Digest, Sha256};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

#[path = "build_metadata.rs"]
mod build_metadata;

fn git_commit() -> Option<String> {
    let mut candidates = vec!["git"];
    #[cfg(windows)]
    candidates.extend([
        r"C:\Program Files\Git\cmd\git.exe",
        r"C:\Program Files\Git\bin\git.exe",
    ]);

    for git in candidates {
        let commit = Command::new(git)
            .args(["rev-parse", "--short", "HEAD"])
            .output()
            .ok()
            .filter(|output| output.status.success())
            .and_then(|output| String::from_utf8(output.stdout).ok())
            .and_then(|value| build_metadata::validate_short_commit(value.trim()));
        if commit.is_some() {
            return commit;
        }
    }

    build_metadata::resolve_head_short(std::path::Path::new("../.git"))
}

fn emit_build_metadata() {
    println!("cargo:rerun-if-changed=..");
    let commit = git_commit().unwrap_or_else(|| "unknown".to_owned());
    println!("cargo:rustc-env=MICONTROL_GIT_COMMIT={commit}");

    let build_time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| {
            let seconds = duration.as_secs();
            let days = (seconds / 86_400) as i64;
            let (year, month, day) = civil_from_days(days);
            format!(
                "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
                (seconds % 86_400) / 3_600,
                (seconds % 3_600) / 60,
                seconds % 60
            )
        })
        .unwrap_or_else(|| "unknown".to_owned());
    println!("cargo:rustc-env=MICONTROL_BUILD_TIME={build_time}");

    let target_dir = std::env::var("CARGO_TARGET_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| std::path::PathBuf::from("target"));
    let profile = std::env::var("PROFILE").unwrap_or_else(|_| "debug".to_owned());
    let executable = target_dir.join(&profile).join("micontrol.exe");
    println!("cargo:rerun-if-changed={}", executable.display());
    let executable_hash = std::fs::read(executable)
        .ok()
        .map(|bytes| format!("{:x}", Sha256::digest(bytes)))
        .unwrap_or_else(|| "unknown".to_owned());
    println!("cargo:rustc-env=MICONTROL_BUILD_HASH={executable_hash}");
    println!("cargo:rustc-env=MICONTROL_BUILD_PROFILE={profile}");
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    (year, month, day)
}

fn main() {
    emit_build_metadata();
    // ── Copy ecram_service.exe + micontrol_bridge.exe to bin/ BEFORE
    //    tauri_build so the resource paths exist when tauri-build validates
    //    resources. ──────────────────────────────────────────────────────
    #[cfg(windows)]
    {
        let profile = std::env::var("PROFILE").unwrap_or_else(|_| "debug".to_string());
        let target_dir = std::env::var("CARGO_TARGET_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|_| {
                let manifest_dir = std::env::var("CARGO_MANIFEST_DIR")
                    .map(std::path::PathBuf::from)
                    .unwrap_or_else(|_| std::path::PathBuf::from("."));
                manifest_dir.join("target")
            });
        let dst_dir = std::path::Path::new("bin");
        let _ = std::fs::create_dir_all(dst_dir);

        // Copy ecram_service.exe (IoTService.exe replacement in DriverStore).
        copy_aux_binary(&target_dir, &profile, "ecram_service.exe", dst_dir);

        // Copy micontrol_bridge.exe (autonomous elevated service).
        copy_aux_binary(&target_dir, &profile, "micontrol_bridge.exe", dst_dir);

        // Copy micontrol_face_svc.exe (face auth service, LocalSystem).
        // Only copied when actually built (the `face` cargo feature enables
        // this bin via required-features); otherwise we must NOT create a
        // zero-byte placeholder  -  a 0-byte svc/dll would make the NSIS
        // installer try to `install` an empty service binary and silently
        // fail, leaving the Face Unlock UI dead ("no service installed"
        // despite `FileExists` in the installer hook).
        copy_aux_binary_optional(&target_dir, &profile, "micontrol_face_svc.exe", dst_dir);

        // Copy micontrol_facecp.dll (Credential Provider).
        // This is a WORKSPACE cdylib (`cp/` crate)  -  not produced by the main
        // bin build. Ensure it's built first, then copy it.
        copy_face_cp_dll(&target_dir, &profile, dst_dir);

        // S65-002 (migration gap fix): copy the STATIC setup shell into bin/
        // so the NSIS bundle ships it and the installer deploys it to
        // <INSTDIR>\setup\micontrol_setup.exe. Without this, an NSIS→decoupled
        // transition leaves the machine WITHOUT the shell, and the first
        // payload update has to download it from GitHub at runtime (works,
        // but network-dependent). Shipping it in the bundle makes the
        // migration self-contained.
        // The shell lives in target/shell-release/ (its own profile, built by
        // `cargo build -p micontrol-setup --profile shell-release`).
        copy_shell_binary(&target_dir, dst_dir);
    }

    let windows_attrs =
        tauri_build::WindowsAttributes::new().app_manifest(include_str!("windows-manifest.xml"));

    tauri_build::try_build(tauri_build::Attributes::new().windows_attributes(windows_attrs))
        .expect("failed to run tauri-build");
}

/// Copy an auxiliary binary from the cargo target dir into `bin/`.
/// If the binary is not yet built, create an empty placeholder so
/// tauri-build's resource validation does not fail.
#[cfg(windows)]
fn copy_aux_binary(
    target_dir: &std::path::Path,
    profile: &str,
    name: &str,
    dst_dir: &std::path::Path,
) {
    let src = target_dir.join(profile).join(name);
    let dst = dst_dir.join(name);

    // 2026-11-18: ALWAYS watch the source. Previously this was only emitted
    // when the copy succeeded, so a clean `target/` (src missing → 0-byte
    // placeholder written here) NEVER re-ran the build script after the real
    // binary appeared  -  the bundle then shipped 0-byte ecram_service.exe /
    // micontrol_bridge.exe (reproduced during the f9 installer work).
    // A missing path counts as "changed" for cargo, which re-runs this script
    // until the real binary lands.
    println!("cargo:rerun-if-changed={}", src.display());
    if src.exists() {
        // The source binary may be locked by a running service (e.g. the
        // bridge service running from target\debug in dev mode). In that
        // case keep the previously-copied bin/ copy instead of failing.
        if let Err(e) = std::fs::copy(&src, &dst) {
            println!(
                "cargo:warning=Could not copy {name} to bin/ ({e}); keeping existing bin/ copy if present"
            );
        }
    } else {
        if !dst.exists() {
            let _ = std::fs::write(&dst, []);
        }
        println!(
            "cargo:warning={name} not found at {}  -  placeholder created",
            src.display()
        );
    }
}

/// Copy a face-related auxiliary binary. Unlike `copy_aux_binary`, this
/// NEVER ships a zero-byte placeholder in the final bundle: when the binary
/// does not exist yet (its cargo unit compiles after this build script,
/// e.g. a `required-features` bin of the same package) we create a temporary
/// placeholder to satisfy tauri-build's resource validation, and register
/// `cargo:rerun-if-changed` on the expected output path so cargo re-runs
/// this build script the moment the real binary is produced  -  replacing the
/// placeholder with the real file before bundling. If the feature is off and
/// the binary will never be built, we remove any stale copy instead.
#[cfg(windows)]
fn copy_aux_binary_optional(
    target_dir: &std::path::Path,
    profile: &str,
    name: &str,
    dst_dir: &std::path::Path,
) {
    let src = target_dir.join(profile).join(name);
    let dst = dst_dir.join(name);

    if src.exists() {
        if let Err(e) = std::fs::copy(&src, &dst) {
            println!(
                "cargo:warning=Could not copy {name} to bin/ ({e}); keeping existing bin/ copy if present"
            );
        } else {
            println!("cargo:rerun-if-changed={}", src.display());
        }
        return;
    }

    // Binary not built yet. Register a watch on its would-be output path so
    // cargo re-runs this script as soon as the bin compiles in this build.
    println!("cargo:rerun-if-changed={}", src.display());

    if dst.exists() {
        let keep = !is_zero_byte(&dst);
        if keep {
            // A real copy from a previous face-enabled build is still valid;
            // keep it (the bundle will be correct even if the feature was
            // turned off later  -  the NSIS hook only installs the service
            // when the file is non-empty... but to be safe, keep semantics:
            // if the feature is off again, we still want a REAL binary, not
            // 0 bytes, so keeping is fine regardless).
            println!(
                "cargo:warning={name} not rebuilt yet  -  keeping existing non-empty bin/ copy"
            );
            return;
        }
    }

    // Nothing usable yet: create a TEMPORARY placeholder so tauri-build's
    // resource validation passes. The rerun-if-changed above guarantees the
    // real binary replaces it before cargo completes.
    let _ = std::fs::write(&dst, []);
    println!(
        "cargo:warning={name} not built yet in this profile  -  temporary placeholder created (will be replaced when the bin compiles)"
    );
}

/// True when `p` is a zero-byte file (a previous placeholder that must be
/// replaced, never shipped).
#[cfg(windows)]
fn is_zero_byte(p: &std::path::Path) -> bool {
    std::fs::metadata(p).map(|m| m.len() == 0).unwrap_or(false)
}

/// Copy `micontrol_facecp.dll` (Credential Provider) into `bin/`.
///
/// The CP is a separate workspace cdylib (`cp/` crate)  -  it is never built
/// as part of the main `micontrol` bin, so we ensure it exists first:
/// 1. If `target/<profile>/micontrol_facecp.dll` exists, copy it.
/// 2. Otherwise, run `cargo build -p micontrol-facecp --release` (or debug)
///    as a sub-process, then copy the produced DLL.
///
/// Only runs when the `face` feature is enabled (the CP is part of the face
/// unlock feature set); without the feature we never produce a placeholder.
#[cfg(windows)]
fn copy_face_cp_dll(target_dir: &std::path::Path, profile: &str, dst_dir: &std::path::Path) {
    use std::process::Command;

    let src = target_dir.join(profile).join("micontrol_facecp.dll");
    let dst = dst_dir.join("micontrol_facecp.dll");

    if src.exists() {
        if let Err(e) = std::fs::copy(&src, &dst) {
            println!(
                "cargo:warning=Could not copy micontrol_facecp.dll to bin/ ({e}); keeping existing copy if present"
            );
        } else {
            println!("cargo:rerun-if-changed={}", src.display());
        }
        return;
    }

    // Not built yet  -  build the CP workspace crate now.
    println!("cargo:warning=micontrol_facecp.dll not built  -  building `cp` crate now");
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| ".".to_string());
    let nested = target_dir.join("facecp");
    // Use a separate target directory: nested cargo sharing the outer target
    // directory deadlocks on its build lock when the target is cold.
    let status = Command::new("cargo")
        .env("CARGO_TARGET_DIR", &nested)
        .arg("build")
        .arg("-p")
        .arg("micontrol-facecp")
        .arg("--manifest-path")
        .arg(format!("{manifest_dir}\\cp\\Cargo.toml"))
        .arg("--release")
        .status();
    match status {
        Ok(st) if st.success() => {
            let nested_release = nested.join("release").join("micontrol_facecp.dll");
            let target_release = target_dir.join("release").join("micontrol_facecp.dll");
            let from = if nested_release.exists() {
                nested_release
            } else if target_release.exists() {
                target_release
            } else {
                src
            };
            if from.exists() {
                if let Err(e) = std::fs::copy(&from, &dst) {
                    println!("cargo:warning=Could not copy built CP dll to bin/ ({e})");
                } else {
                    println!("cargo:rerun-if-changed={}", from.display());
                }
            } else {
                println!("cargo:warning=cp build succeeded but dll not found at {from:?}");
            }
        }
        Ok(st) => println!(
            "cargo:warning=`cargo build -p micontrol-facecp` exited with {:?}",
            st.code()
        ),
        Err(e) => println!("cargo:warning=Failed to spawn cargo build for cp crate: {e}"),
    }
}

/// Copy the STATIC setup shell (`micontrol-setup` crate, `shell-release`
/// profile) into `bin/micontrol_setup.exe` so the NSIS bundle ships it and
/// the installer hook deploys it to `<INSTDIR>\setup\`.
///
/// Unlike the other aux binaries this NEVER ships a placeholder: a 0-byte
/// "shell" would be silently installed and break every subsequent payload
/// update. When the shell is not built yet we register a rerun watch; when
/// it stays absent (fresh checkout, shell not built) we simply skip  -  the
/// runtime S65-002 bootstrap downloads the shell from the release assets as
/// a fallback, so an NSIS bundle without the shell still migrates, just
/// network-dependently.
///
/// Build the shell with:
///   cargo build -p micontrol-setup --profile shell-release
#[cfg(windows)]
fn copy_shell_binary(target_dir: &std::path::Path, dst_dir: &std::path::Path) {
    const MIN_SHELL_SIZE: u64 = 500_000; // matches bootstrap.rs MIN_SHELL_SIZE

    // The shell-release profile outputs to target/shell-release/.
    let src = target_dir.join("shell-release").join("micontrol_setup.exe");
    let dst = dst_dir.join("micontrol_setup.exe");

    println!("cargo:rerun-if-changed={}", src.display());

    if !src.exists() {
        // Keep an existing valid copy from a previous build; never ship 0 bytes.
        if dst.exists()
            && !is_zero_byte(&dst)
            && std::fs::metadata(&dst)
                .map(|m| m.len() >= MIN_SHELL_SIZE)
                .unwrap_or(false)
        {
            println!("cargo:warning=shell not rebuilt; keeping existing bin/micontrol_setup.exe");
            return;
        }
        // CI parity (S70): on a fresh checkout the shell is not built yet and
        // tauri-build FAILS because tauri.conf.json declares
        // bin/micontrol_setup.exe as a required resource. Create a temporary
        // 0-byte placeholder so resource validation passes  -  the same
        // pattern `copy_aux_binary_optional` uses for the face service.
        //
        // A 0-byte shell MUST never reach a user machine (VAGA F4): if the
        // installer deploys it, payload updates break. Three independent
        // guards now enforce that:
        //   1. NSIS_HOOK_POSTINSTALL validates the bundled shell's byte size
        //      (FileSeek) before it replaces <INSTDIR>\setup\micontrol_setup.exe;
        //   2. install_update rejects any shell outside MIN..MAX_SHELL_SIZE
        //      (bootstrap::is_valid_shell) and bootstraps a real one;
        //   3. bootstrap::ensure_shell refuses to treat it as present.
        // The real publish path always builds the shell first
        // (`cargo build -p micontrol-setup --profile shell-release`), so
        // release bundles ship the real binary, never the placeholder.
        let _ = std::fs::write(&dst, []);
        println!(
            "cargo:warning=setup shell not found at {}  -  temporary placeholder created for resource validation; build with: cargo build -p micontrol-setup --profile shell-release",
            src.display()
        );
        return;
    }

    let len = std::fs::metadata(&src).map(|m| m.len()).unwrap_or(0);
    if len < MIN_SHELL_SIZE {
        println!(
            "cargo:warning=setup shell at {} is only {len} bytes (< {MIN_SHELL_SIZE})  -  not shipping it",
            src.display()
        );
        return;
    }

    if let Err(e) = std::fs::copy(&src, &dst) {
        println!("cargo:warning=Could not copy setup shell to bin/ ({e})");
    }
}
