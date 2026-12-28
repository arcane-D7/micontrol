; MiControl — custom NSIS installer hooks
; Adds:
;   • Startup-with-Windows registration (auto-start)
;   • Hardware driver installation (VirtualControlHID + IoTDriver)
;   • ecram_service deployment into the DriverStore
;   • MiControlElevated scheduled task + autonomous MiControlBridge service
;   • Face Unlock: MiControlFace auth service + micontrol_facecp.dll (CP)

; NOTE: Tauri v2 invokes `NSIS_HOOK_PREINSTALL` / `NSIS_HOOK_POSTINSTALL` /
;       `NSIS_HOOK_PREUNINSTALL` / `NSIS_HOOK_POSTUNINSTALL` from the
;       installer.nsi template.  (The Tauri v1 names `customHeader`,
;       `customPageBefore`, `customInstall`, `customUnInstall` are NOT called
;       by the custom template in this project — this was the reason the Face
;       Unlock service + drivers were silently skipped during install.)

!macro NSIS_HOOK_PREINSTALL
  ; Nothing to do before files are written.
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; ── Decoupled installer migration (S65-002) ───────────────────────────────
  ; Deploy the STATIC setup shell to <INSTDIR>\setup\micontrol_setup.exe.
  ; From this point on, payload updates are applied by the shell (which never
  ; replaces itself) instead of the NSIS installer killing the bridge that
  ; launched it. The shell binary has a stable hash across releases, so an
  ; unconditional copy is safe and keeps the deployed shell fresh.
  ;
  ; VAGA F4 (audit 2026-11-08 §8.1): the bundled resource was deployed
  ; verbatim, and a **0-byte** resource left
  ; `setup\micontrol_setup.exe` unusable since 2026-11-07 — `install_update`
  ; saw a file, skipped the runtime bootstrap, and every payload update died
  ; spawning it. The shell is now size-validated before it replaces anything:
  ; copy to `.new`, check the size, and only then rename over the live shell.
  ; A bad bundle therefore never destroys a working shell.
  ; v2 (2026-11-14): the .new+Rename dance silently failed on every deploy since
  ; 2026-11-08 (the deployed shell stayed the 0-byte file from 2026-11-07 and no
  ; log recorded why). This version logs every decision to
  ; $INSTDIR\setup\install-hook.log, deletes the destination first (a Rename
  ; over an existing file can fail when any handle is open) and retries the
  ; copy three times. The ROOT copy is kept as a local self-heal source for the
  ; app's bootstrap (no network needed).
  CreateDirectory "$INSTDIR\setup"
  FileOpen $9 "$INSTDIR\setup\install-hook.log" w
  ${If} ${FileExists} "$INSTDIR\micontrol_setup.exe"
    FileWrite $9 "root copy: present$\r$\n"
    StrCpy $0 0
    ClearErrors
    FileOpen $1 "$INSTDIR\micontrol_setup.exe" r
    ${IfNot} ${Errors}
      FileSeek $1 0 END $0
      FileClose $1
    ${EndIf}
    FileWrite $9 "root size: $0 bytes$\r$\n"
    ${If} $0 >= 500000
      StrCpy $8 0
      deploy_retry:
        IntOp $8 $8 + 1
        Delete "$INSTDIR\setup\micontrol_setup.exe.new"
        CopyFiles /SILENT "$INSTDIR\micontrol_setup.exe" "$INSTDIR\setup\micontrol_setup.exe.new"
        StrCpy $1 0
        ClearErrors
        FileOpen $2 "$INSTDIR\setup\micontrol_setup.exe.new" r
        ${IfNot} ${Errors}
          FileSeek $2 0 END $1
          FileClose $2
        ${EndIf}
        FileWrite $9 "attempt $8: new size: $1 bytes$\r$\n"
        ${If} $1 >= 500000
          ClearErrors
          Delete "$INSTDIR\setup\micontrol_setup.exe"
          Rename "$INSTDIR\setup\micontrol_setup.exe.new" "$INSTDIR\setup\micontrol_setup.exe"
          StrCpy $2 0
          ClearErrors
          FileOpen $3 "$INSTDIR\setup\micontrol_setup.exe" r
          ${IfNot} ${Errors}
            FileSeek $3 0 END $2
            FileClose $3
          ${EndIf}
          FileWrite $9 "final size: $2 bytes$\r$\n"
        ${EndIf}
        ${If} $2 < 500000
          ${If} $8 < 3
            Sleep 400
            Goto deploy_retry
          ${EndIf}
        ${EndIf}
      ${If} $2 >= 500000
        FileWrite $9 "RESULT: deployed ($2 bytes)$\r$\n"
        Delete "$INSTDIR\micontrol_setup.exe"
        Delete "$INSTDIR\setup\micontrol_setup.exe.new"
      ${Else}
        FileWrite $9 "RESULT: FAILED after $8 attempts — root copy kept for the app bootstrap$\r$\n"
      ${EndIf}
    ${Else}
      FileWrite $9 "RESULT: root copy too small ($0 bytes) — not deployed; runtime bootstrap owns it$\r$\n"
      Delete "$INSTDIR\micontrol_setup.exe"
    ${EndIf}
  ${Else}
    FileWrite $9 "root copy: MISSING — runtime bootstrap owns it$\r$\n"
  ${EndIf}
  FileClose $9

  ; ── Windows startup (register auto-start; desktop shortcut is handled by
  ;    the installer.nsi template's finish page) ─────────────────────────────
  WriteRegStr SHCTX "Software\Microsoft\Windows\CurrentVersion\Run" \
    "MiControl" '"$INSTDIR\micontrol.exe"'
  DetailPrint "MiControl set to start with Windows."

  ; ── Hardware drivers ──────────────────────────────────────────────────────
  DetailPrint "Installing MiControl hardware drivers..."

  ; VirtualControlHID.sys — required for performance mode switching
  DetailPrint "  > VirtualControlHID.inf"
  nsExec::ExecToLog '"$SYSDIR\pnputil.exe" /add-driver "$INSTDIR\drivers\VirtualControlHID\virtualcontrolhid.inf" /install'
  Pop $0
  ${If} $0 = 0
    DetailPrint "  VirtualControlHID: installed successfully."
  ${ElseIf} $0 = 3010
    DetailPrint "  VirtualControlHID: installed — reboot required to activate."
  ${ElseIf} $0 = 2
    DetailPrint "  VirtualControlHID: pnputil did not run (code $0) — check that the installer ran as Administrator."
  ${Else}
    DetailPrint "  VirtualControlHID: pnputil returned $0 — review required (reboot may be needed)."
  ${EndIf}

  ; IoTDriver.sys + IoTService.exe — required for charging threshold control
  DetailPrint "  > iotdriver.inf"
  nsExec::ExecToLog '"$SYSDIR\pnputil.exe" /add-driver "$INSTDIR\drivers\IoTDriver\iotdriver.inf" /install'
  Pop $0
  ${If} $0 = 0
    DetailPrint "  IoTDriver: installed successfully."
  ${ElseIf} $0 = 3010
    DetailPrint "  IoTDriver: installed — reboot required to activate."
  ${ElseIf} $0 = 2
    DetailPrint "  IoTDriver: pnputil did not run (code $0) — check that the installer ran as Administrator."
  ${Else}
    DetailPrint "  IoTDriver: pnputil returned $0 — review required (reboot may be needed)."
  ${EndIf}

  ; Start IoTSvc if present (fails silently if already running; 1056 benign)
  ; NOTE: intentionally REMOVED. On broken installs (bare binPath) this always
  ; printed a guaranteed "FAILED 2" noise line, and on healthy installs the
  ; deploy block below recreates the service anyway — so it added zero value.
  ; The IoTSvc is (re)created and started ONLY by `ecram_service.exe
  ; install-service` in the deploy block below.

  ; ── Deploy our ecram_service as the DriverStore IoTService.exe ─────────────
  ; The IoTDriver.sys security check requires a process named "IoTService.exe"
  ; located inside the driver's DriverStore FileRepository directory. We must
  ; replace that binary with our ecram_service.exe so EC RAM access works
  ; without the original Xiaomi IoTService (which rejects our IOCTLs).
  ;
  ; NOTE: `FindFirst` in NSIS returns a handle in $R0 and the FIRST match in
  ; $R1 — but a trailing `\IoTService.exe` wildcard yields NO match when the
  ; DriverStore package contains only `.sys`/`.inf` (the IoTService.exe may not
  ; exist). The previous code mis-tested `$R0 = 0` (a handle, never 0) and then
  ; proceeded with an EMPTY $R1 → CopyFiles failed + `sc create binPath=` failed
  ; with error 87 → IoTSvc was DELETED and never recreated. This rewrites the
  ; whole block with deterministic exe discovery + status-aware handling.
  DetailPrint "Deploying ecram_service into the DriverStore..."
  ; Guard (2026-11-18): a cold `target/` can leave a 0-byte placeholder in
  ; bin/ when build.rs did not re-run after the real binary appeared — that
  ; placeholder was then bundled. Never deploy one into the DriverStore: the
  ; resulting service cannot start and looks like a driver fault. Refuse and
  ; say so; the app degrades honestly.
  FileOpen $9 "$INSTDIR\ecram_service.exe" r
  ${If} $9 == ""
    StrCpy $8 0
  ${Else}
    FileSeek $9 0 END $8
    FileClose $9
  ${EndIf}
  ${If} $8 < 500000
    DetailPrint "  ERROR: ecram_service.exe is only $8 bytes (missing or placeholder) — refusing to deploy. EC RAM unavailable; reinstall with a complete build."
  ${Else}
  ; Locate the IoTDriver package dir deterministically.
  StrCpy $R0 ""
  FindFirst $R1 $R2 "$SYSDIR\DriverStore\FileRepository\iotdriver.inf_*"
  ${If} $R1 = ""
    DetailPrint "  Warning: iotdriver.inf_* package not found in DriverStore — ecram_service not deployed."
  ${Else}
    StrCpy $R0 "$SYSDIR\DriverStore\FileRepository\$R2"
    DetailPrint "  IoTDriver package in DriverStore: $R0"
    ; Stop the RUNNING IoTSvc (if any) BEFORE touching files. Guarded by a
    ; RUNNING check (not mere existence) to avoid "[SC] ControlService
    ; FAILED 1062" noise when the service is already stopped.
    nsExec::ExecToLog '"$SYSDIR\cmd.exe" /c ""$SYSDIR\sc.exe" query IoTSvc | "$SYSDIR\findstr.exe" /i "RUNNING" > NUL 2>&1"'
    Pop $R3
    ${If} $R3 = 0
      ; CRITICAL (upgrade race): the OLD IoTSvc has failure actions
      ; `restart/5000/...` — if the SCM auto-restarts it between our `sc stop`
      ; and the file copy, the process re-locks IoTService.exe and CopyFiles
      ; silently keeps the OLD (locked) binary. Disable crash auto-restart
      ; FIRST so a stopped service stays stopped while we replace the file.
      ; (Re-enabled by the fresh `sc failure` after the new create below.)
      nsExec::ExecToLog '"$SYSDIR\sc.exe" failure IoTSvc reset= 0 actions= ""'
      Pop $R3
      nsExec::ExecToLog '"$SYSDIR\sc.exe" stop IoTSvc'
      Pop $R3
      Sleep 2000
    ${EndIf}
    ; Kill any lingering process that holds a lock on the binary.
    nsExec::ExecToLog '"$SYSDIR\taskkill.exe" /F /IM IoTService.exe'
    Pop $R3
    nsExec::ExecToLog '"$SYSDIR\taskkill.exe" /F /IM ecram_service.exe'
    Pop $R3
    Sleep 1000
    ; Candidate destination: the package dir's IoTService.exe.
    StrCpy $R4 "$R0\IoTService.exe"
    ; Backup existing binary (once) if present — gives a rollback point.
    ; NOTE: on an ACL-clean machine this CopyFiles fails too ("Copy failed"):
    ; the package dir is SYSTEM-writable only, so there is no backup to make.
    ; That is non-fatal by design — the .bak is a convenience, not a guard.
    ${If} ${FileExists} "$R4"
      ${IfNot} ${FileExists} "$R4.bak"
        CopyFiles /SILENT "$R4" "$R4.bak"
      ${EndIf}
    ${EndIf}
    ; Replace it with ours.
    CopyFiles /SILENT "$INSTDIR\ecram_service.exe" "$R4"
    ; ── VERIFY the copy byte-for-byte (`fc /b`) ───────────────────────────
    ; CopyFiles NEVER reports an error and, when the write is DENIED, it
    ; silently leaves the destination untouched. On a CLEAN machine the
    ; DriverStore package dir carries the DEFAULT ACL: only SYSTEM /
    ; TrustedInstaller may write there — an elevated Administrator cannot —
    ; so every CopyFiles on this path fails ("Copy failed" in the log) and
    ; $R4 keeps the OEM Xiaomi IoTService.exe. The old `${FileExists}` test
    ; therefore PASSED on exactly the machines where nothing had been
    ; replaced, the installer printed "ecram_service deployed" (a lie) and
    ; `install-service` then ran against the OEM binary, which cannot run
    ; standalone → exit 0xC0000135 (STATUS_DLL_NOT_FOUND, "-1073741515")
    ; and the whole installation Aborted.
    ; This dev machine's DriverStore dir has an explicit `MAFSC\mafsc:(F)`
    ; ACE, which is why the bug never reproduced here.
    ; `fc /b` exit code: 0 = identical, 1 = different, 2 = file missing.
    ; Its output goes to NUL: two 1-3 MB binaries that differ produce a
    ; multi-hundred-line diff and the nsExec capture truncates at 1 KB
    ; anyway — only the exit code matters. This `cmd /c "..." > NUL 2>&1`
    ; form is the same pattern as the sc|findstr calls below and was
    ; verified on this host: 0 identical, 1 different, 2 missing.
    StrCpy $R7 0            ; 0 = destination NOT proven identical to ours
    nsExec::ExecToStack '"$SYSDIR\cmd.exe" /c ""$SYSDIR\fc.exe" /b "$INSTDIR\ecram_service.exe" "$R4" > NUL 2>&1"'
    Pop $R3                 ; fc exit code
    Pop $R6                 ; drain (empty by construction)
    ${If} $R3 = 0
      StrCpy $R7 1
    ${EndIf}
    !if 0
      ; TEST HOOK — compiled out (never shipped). Flip to `!if 1` for a
      ; throwaway build to force the ACL fallback on ANY machine: the first
      ; `fc /b` result is discarded, so the code must take the SYSTEM copy
      ; path and still end with the IoTSvc service RUNNING. Verify the
      ; DetailPrint line "retrying as SYSTEM" in the install log, then
      ; revert (`!if 0`) before committing.
      StrCpy $R7 0
    !endif
    ${If} $R7 = 0
      ; ── ACL fallback: copy as SYSTEM via a one-shot scheduled task ──────
      ; The copy is the ONLY step that needs SYSTEM; stop/kill/SCM all work
      ; from an elevated admin. A .cmd in $SYSDIR (no spaces in the path)
      ; keeps quoting trivial and returns the real errorlevel through
      ; `exit /b %ERRORLEVEL%` — a scheduled task does not propagate the
      ; batch errorlevel by itself, so the poll below uses `fc /b` as the
      ; only source of truth.
      DetailPrint "  Copy did not land (fc /b mismatch) - retrying as SYSTEM (DriverStore ACL)..."
      ClearErrors
      FileOpen $R9 "$SYSDIR\MCIoTSvcCopy.cmd" w
      ${If} ${Errors}
        DetailPrint "  WARNING: cannot write $SYSDIR\MCIoTSvcCopy.cmd (access denied)."
      ${Else}
        FileWrite $R9 "@echo off$\r$\n"
        FileWrite $R9 "copy /y $\"$INSTDIR\ecram_service.exe$\" $\"$R4$\" > NUL 2>&1$\r$\n"
        FileWrite $R9 "exit /b %ERRORLEVEL%$\r$\n"
        FileClose $R9
        ; Task XML: SYSTEM principal + disabled trigger driven by /run (the
        ; same proven pattern as MiControlElevated above); NO xml prolog.
        ; `LogonType` MUST be omitted for S-1-5-18 — on Win11 26200 a
        ; `ServiceAccount` logon type is rejected with "The task XML
        ; contains a value which is incorrectly formatted or out of range
        ; (1,293):LogonType:ServiceAccount" (verified), while the same XML
        ; without LogonType parses and creates fine.
        ; ExecutionTimeLimit PT60S: the copy takes well under a second, but
        ; a hung task must never linger on the machine.
        FileOpen $R9 "$TEMP\MCIoTSvcFix.xml" w
        FileWrite $R9 '<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task"><Triggers><TimeTrigger><StartBoundary>2000-01-01T00:00:00</StartBoundary><Enabled>false</Enabled></TimeTrigger></Triggers><Principals><Principal id="Author"><UserId>S-1-5-18</UserId><RunLevel>HighestAvailable</RunLevel></Principal></Principals><Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><ExecutionTimeLimit>PT60S</ExecutionTimeLimit><Enabled>true</Enabled></Settings><Actions Context="Author"><Exec><Command>$SYSDIR\cmd.exe</Command><Arguments>/c "$SYSDIR\MCIoTSvcCopy.cmd"</Arguments></Exec></Actions></Task>'
        FileClose $R9
        nsExec::ExecToLog '"$SYSDIR\schtasks.exe" /create /tn "MiControlIoTSvcFix" /xml "$TEMP\MCIoTSvcFix.xml" /f'
        Pop $R3
        Delete "$TEMP\MCIoTSvcFix.xml"
        ${If} $R3 = 0
          nsExec::ExecToLog '"$SYSDIR\schtasks.exe" /run /tn "MiControlIoTSvcFix"'
          Pop $R3
          ; Poll the REAL result (`fc /b` every 1 s, 15 attempts ≈ 15 s).
          StrCpy $R8 0
          iot_acl_copy_wait:
            nsExec::ExecToStack '"$SYSDIR\cmd.exe" /c ""$SYSDIR\fc.exe" /b "$INSTDIR\ecram_service.exe" "$R4" > NUL 2>&1"'
            Pop $R3
            Pop $R6
            ${If} $R3 = 0
              StrCpy $R7 1
              Goto iot_acl_copy_done
            ${EndIf}
            Sleep 1000
            IntOp $R8 $R8 + 1
            ${If} $R8 < 15
              Goto iot_acl_copy_wait
            ${EndIf}
          iot_acl_copy_done:
          ${If} $R7 = 1
            DetailPrint "  ecram_service copied as SYSTEM (fc /b verified)."
          ${Else}
            DetailPrint "  WARNING: SYSTEM copy did not land either (fc /b still differs)."
          ${EndIf}
        ${Else}
          DetailPrint "  WARNING: could not register the one-shot SYSTEM copy task (code $R3)."
        ${EndIf}
        ; Cleanup: neither the task nor the .cmd may outlive this block.
        nsExec::ExecToLog '"$SYSDIR\schtasks.exe" /delete /tn "MiControlIoTSvcFix" /f'
        Pop $R3
        Delete "$SYSDIR\MCIoTSvcCopy.cmd"
        ${If} ${FileExists} "$SYSDIR\MCIoTSvcCopy.cmd"
          Sleep 500
          Delete "$SYSDIR\MCIoTSvcCopy.cmd"
        ${EndIf}
      ${EndIf}
    ${EndIf}
    ; ── NEVER run install-service over the OEM binary ─────────────────────
    ; EC RAM is a BONUS: without it the app still installs and runs (charge
    ; limit + EC sensors degrade to "unavailable"). Aborting here left a
    ; clean-machine user with NO app at all, which is strictly worse than a
    ; degraded install. The elevated helper's ensure_service_running()
    ; re-attempts this copy (bridge service = LocalSystem, which HAS write
    ; access to the DriverStore) on the first app start, so a failure here
    ; is a deferred repair, not a permanent loss.
    ${If} $R7 = 0
      DetailPrint "  ERROR: EC RAM indisponivel: nao foi possivel substituir o IoTService.exe no DriverStore (ACL); a app tenta auto-corrigir no arranque via servico elevado."
      ; Leave the machine no worse than we found it: this block already
      ; stopped the service and cleared its crash-restart actions. Re-arm
      ; them (no-op when the entry is absent) so a surviving service can
      ; still recover. Deliberately NO `sc start` here: the file we refused
      ; to replace may be the OEM binary, and starting it would be the same
      ; mistake as install-service over it. The app's watchdog starts the
      ; service on first launch, after its SYSTEM copy has fixed the file.
      nsExec::ExecToLog '"$SYSDIR\sc.exe" failure IoTSvc reset= 86400 actions= restart/5000/restart/10000/restart/30000'
      Pop $R3
      Goto iot_deploy_done
    ${EndIf}
    DetailPrint "  ecram_service deployed -> $R4"
    ; Now recreate the service pointing to the deployed binary (idempotent:
    ; the old service may have a stale binPath or be missing entirely).
    ; SCM DeleteService is ASYNC: the entry lingers until all open handles
    ; close and the service stops. A fixed Sleep(1000) is not guaranteed —
    ; `sc create` then fails with 1072 (marked for delete) or 1073 (exists).
    ; Wait until `sc query` reports the service is GONE (exit != 0) or timeout.
    nsExec::ExecToLog '"$SYSDIR\sc.exe" delete IoTSvc'
    Pop $R3
    StrCpy $R5 0           ; delete-confirm retry counter
    iot_delete_wait:
      nsExec::ExecToStack '"$SYSDIR\sc.exe" query IoTSvc'
      Pop $R3
      Pop $R6             ; drain output
      ${If} $R3 <> 0
        Goto iot_deleted  ; 1060 = service does not exist → gone
      ${EndIf}
      Sleep 500
      IntOp $R5 $R5 + 1
      ${If} $R5 < 20      ; up to ~10 s
        Goto iot_delete_wait
      ${EndIf}
      DetailPrint "  ERROR: IoTSvc was not removed from SCM (open handle / pending delete) - service recreation skipped."
      ; The binary is already OURS and verified, but this block disabled the
      ; crash-restart actions above; re-arm them so the surviving entry can
      ; still recover. The app's ensure_service_running() reconfigures the
      ; service on the next start — no Abort: the app must install.
      nsExec::ExecToLog '"$SYSDIR\sc.exe" failure IoTSvc reset= 86400 actions= restart/5000/restart/10000/restart/30000'
      Pop $R3
      Goto iot_deploy_done
    iot_deleted:
    DetailPrint "  IoTSvc removed from SCM (confirmed)."
    ; CRITICAL: the IoTSvc service is created by the Rust binary
    ; (`ecram_service.exe install-service <path>`), NOT by `sc create` here.
    ; The SCM requires the binPath to be `"C:\...\IoTService.exe" service`
    ; with the QUOTES + `service` token embedded IN THE VALUE — that is the
    ; only form that reliably reaches RUNNING (verified empirically: a bare
    ; binPath makes `sc start` fail with error 2 even when the file exists).
    ; NSIS's ExecToLog passes the command line through CommandLineToArgvW,
    ; which strips outer quotes, so writing `binPath= "\"$R4\" service"` in
    ; NSIS stores a BARE path → StartService FAILED 2. std::process::Command
    ; (used by install-service) escapes the embedded quotes correctly.
    nsExec::ExecToLog '"$INSTDIR\ecram_service.exe" install-service "$R4"'
    Pop $R3
    ${If} $R3 = 0
      ; install-service already verified RUNNING — do a final confirm poll.
      StrCpy $R5 0         ; RUNNING-confirm retry counter
      iot_run_wait:
        nsExec::ExecToStack '"$SYSDIR\cmd.exe" /c ""$SYSDIR\sc.exe" query IoTSvc | "$SYSDIR\findstr.exe" /c:"RUNNING" > NUL 2>&1"'
        Pop $R3
        Pop $R6           ; drain output
        ${If} $R3 = 0
          Goto iot_running
        ${EndIf}
        Sleep 500
        IntOp $R5 $R5 + 1
        ${If} $R5 < 30
          Goto iot_run_wait
        ${EndIf}
        DetailPrint "  ERROR: IoTSvc did not reach RUNNING after install-service. Checking binPath..."
        nsExec::ExecToLog '"$SYSDIR\sc.exe" qc IoTSvc'
        Pop $R3
        ; install-service itself succeeded (exit 0) and the binary IS ours,
        ; so this is a service-start failure, not an EC-RAM veto. Warn and
        ; keep installing — the app's elevated helper starts it on next launch.
        DetailPrint "  WARNING: EC RAM indisponivel (IoTSvc nao chegou a RUNNING); a app tenta auto-corrigir no arranque."
        Goto iot_deploy_done
      iot_running:
        DetailPrint "  IoTSvc recreated and RUNNING with ecram_service (verified)."
    ${Else}
      DetailPrint "  ERROR: ecram_service install-service returned $R3 — service NOT recreated."
      DetailPrint "  WARNING: EC RAM indisponivel (servico IoTSvc nao criado); a app tenta auto-corrigir no arranque."
      Goto iot_deploy_done
    ${EndIf}
  ${EndIf}
  iot_deploy_done:
  FindClose $R1
  ${EndIf}

  ; ── Scheduled task for elevated hardware operations (no UAC on use) ────────
  ; Registered via XML so we can set MultipleInstancesPolicy=StopExisting and
  ; ExecutionTimeLimit=PT30S, preventing the task from getting stuck in "Queued"
  ; state if a previous elevated helper is still running.
  ; Uses nsExec directly — works when installer is run elevated.
  ; If installer is not elevated, schtasks /create fails silently and the app's
  ; self-healing (ensure_task_correct_path) will fix it on first run via UAC.
  DetailPrint "Registering MiControlElevated scheduled task..."
  ; Write the task XML with native NSIS file commands (FileOpen/FileWrite/FileClose).
  ; NOTE: this installer template is built with `Unicode true`, so FileWrite
  ; emits UTF-16 LE with BOM. The previous `<?xml version="1.0" encoding="UTF-8"?>`
  ; prolog then conflicts with the actual encoding and schtasks fails with
  ; "(1,40): unable to switch the encoding". An XML document without prolog is
  ; still valid — schtasks auto-detects the BOM and parses it fine.
  FileOpen $0 "$TEMP\MCElev.xml" w
  FileWrite $0 '<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task"><Triggers><TimeTrigger><StartBoundary>2000-01-01T00:00:00</StartBoundary><Enabled>false</Enabled></TimeTrigger></Triggers><Principals><Principal id="Author"><LogonType>InteractiveToken</LogonType><RunLevel>HighestAvailable</RunLevel></Principal></Principals><Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><ExecutionTimeLimit>PT120S</ExecutionTimeLimit><Enabled>true</Enabled></Settings><Actions Context="Author"><Exec><Command>"$INSTDIR\micontrol.exe"</Command><Arguments>--elevated</Arguments></Exec></Actions></Task>'
  FileClose $0
  nsExec::ExecToLog '"$SYSDIR\schtasks.exe" /delete /tn "MiControlElevated" /f'
  Pop $0
  ; Validate the create actually succeeded — a failed create must not print
  ; a misleading "registered: <code>" as if it were OK. The app's self-heal
  ; (ensure_task_correct_path) is still the fallback if this fails.
  nsExec::ExecToLog '"$SYSDIR\schtasks.exe" /create /tn "MiControlElevated" /xml "$TEMP\MCElev.xml" /f'
  Pop $0
  Delete "$TEMP\MCElev.xml"
  ${If} $0 = 0
    DetailPrint "  MiControlElevated task registered: OK"
  ${Else}
    DetailPrint "  WARNING: schtasks /create MiControlElevated returned $0 — the app will self-heal on first run (ensure_task_correct_path)."
  ${EndIf}

  ; ── Autonomous elevated bridge service (MiControlBridge) ────────────────────
  ; Installed as a Windows service running as NT AUTHORITY\SYSTEM. Provides a
  ; named pipe (\\.\pipe\micontrol_bridge) for privileged commands WITHOUT any
  ; UAC prompt after installation. The main app prefers this path; the
  ; scheduled task above remains only as a fallback.
  ;
  ; NOTE: `micontrol_bridge.exe install` is SELF-HEALING on SCM races: its
  ; Rust install routine already does `sc stop` + delete-wait + retries
  ; `sc create` while the entry is "marked for deletion" (error 1072). We
  ; also kill it in PREINSTALL (KillAppProcess → KillBridgeProcess), so it
  ; is already stopped by the time we get here. This block simply re-arms:
  ; delete-wait (confirm 1060) is done by KillBridgeProcess in Section Install.
  DetailPrint "Installing MiControlBridge service (autonomous elevated bridge)..."
  nsExec::ExecToLog '"$INSTDIR\micontrol_bridge.exe" install'
  Pop $0
  ${If} $0 = 0
    DetailPrint "  MiControlBridge service installed: $0 (OK)"
  ${Else}
    DetailPrint "  WARNING: MiControlBridge install returned code $0 — attempting direct sc.exe fallback."
    ; S55 FIX 26: `install` can fail on upgrades when the old service entry is
    ; stuck marked-for-delete (stale SCM handles held by the dying parent
    ; service that spawned this installer) — a plain `Abort` here left the
    ; machine with NO service and NO self-heal path for regular users.
    ; Fallback chain, all best-effort:
    ;   1. wait up to 30s for the pending delete to settle
    ;   2. `sc create` + failure-actions + `sc start` directly
    ; The app ALSO self-heals at next start (ensure_bridge_service), so a
    ; worst-case failure here is recoverable, not fatal.
    StrCpy $1 0
    bridge_retry_wait:
      nsExec::ExecToLog '"$SYSDIR\sc.exe" query MiControlBridge'
      Pop $2
      ${If} $2 <> 0
        Goto bridge_retry_create   ; 1060 = entry gone → create now
      ${EndIf}
      Sleep 1000
      IntOp $1 $1 + 1
      ${If} $1 < 30
        Goto bridge_retry_wait
      ${EndIf}
    bridge_retry_create:
      nsExec::ExecToLog '"$SYSDIR\sc.exe" create MiControlBridge binPath= "\"$INSTDIR\micontrol_bridge.exe\" service" start= auto DisplayName= "MiControl Bridge Service"'
      Pop $2
      nsExec::ExecToLog '"$SYSDIR\sc.exe" failure MiControlBridge reset= 86400 actions= restart/5000/restart/10000/restart/30000'
      Pop $2
      nsExec::ExecToLog '"$SYSDIR\sc.exe" start MiControlBridge'
      Pop $2
      nsExec::ExecToLog '"$SYSDIR\sc.exe" query MiControlBridge'
      Pop $2
      ${If} $2 = 0
        DetailPrint "  MiControlBridge service created via direct sc.exe fallback."
      ${Else}
        DetailPrint "  WARNING: MiControlBridge could not be created — the app will self-heal on next start (elevated path)."
      ${EndIf}
    ; S55 FIX 26: never Abort the whole installer for the bridge service.
    ; Files are already in place; the app itself works without the service
    ; (elevated ops degrade gracefully) and self-heals on next start.
  ${EndIf}

  ; ── Face Unlock (Windows Hello-style, RGB webcam) ──────────────────────────
  ; Optional: the auth service + Credential Provider + models. All guarded —
  ; if the files are missing from the bundle, the app still works (the Face
  ; Unlock tab will show the service as not installed).
  DetailPrint "Setting up Face Unlock..."
  ${If} ${FileExists} "$INSTDIR\micontrol_face_svc.exe"
    ; Cleanup the OLD service entry first (idempotent). The previous
    ; `install` path UPDATEs the existing service in place — if the old
    ; process is mid-shutdown (slow camera teardown) the SCM refuses the
    ; change_config with ERROR_SERVICE_MARKED_FOR_DELETE / ACCESS_DENIED,
    ; which previously Aborted the whole installer. Deleting the entry first
    ; (delete is async-safe — the SCM completes it once the handle closes)
    ; and then creating fresh avoids that class of failure entirely.
    DetailPrint "  Removing old MiControlFace service entry (if present)..."
    nsExec::ExecToLog '"$SYSDIR\sc.exe" delete MiControlFace'
    Pop $1
    ; EXPECTED SIDE EFFECT (P2-face, recheck 2026-11-11): deleting a RUNNING
    ; service kills the process without SERVICE_CONTROL_STOP, so the SCM logs
    ; three things per install: Event 7031 for the old instance, then the
    ; service's own restart action, then a second 7031 from the post-install
    ; start/stop cycle. Both are benign as long as the service ends RUNNING
    ; (verified: face_svc.log shows stopping -> starting on every install,
    ; 13:12 / 15:33 / 16:36 / 20:15). Do not "fix" this by adding a stop
    ; first: stop waits on the camera teardown, which is the ERROR_SERVICE_
    ; MARKED_FOR_DELETE failure this delete-first order was introduced for.
    ; See docs/LOGGING.md §3 "O que não é um crash".
    ; Install the LocalSystem auth service (auto-start) as a FRESH service.
    nsExec::ExecToLog '"$INSTDIR\micontrol_face_svc.exe" install'
    Pop $0
    ${If} $0 = 0
      DetailPrint "  MiControlFace service install: $0 (OK)"
    ${Else}
      ; Face Unlock is OPTIONAL: a failed auth service must never block the
      ; core app installer (the app runs fine without it; the Face tab shows
      ; the service as unavailable). Log the failure, continue the install,
      ; and let the post-install verification report the real state.
      DetailPrint "  WARNING: MiControlFace service install returned $0 (Face Unlock will remain unavailable on this upgrade)."
    ${EndIf}
  ${Else}
    DetailPrint "  Note: micontrol_face_svc.exe not found in bundle — Face Unlock disabled."
  ${EndIf}
  ${If} ${FileExists} "$INSTDIR\micontrol_facecp.dll"
    ; Register the Face Unlock Credential Provider. This DLL is a COM
    ; class factory (DllGetClassObject/DllCanUnloadNow) WITHOUT
    ; DllRegisterServer — regsvr32 therefore always fails (error 4).
    ; Registration is done by writing the CLSID + Credential Providers
    ; registry keys (the standard explicit registration for custom CPs):
    ;   HKLM\SOFTWARE\Classes\CLSID\{E071A7CE-5D7F-4063-9A10-AE39AEC64EE8}
    ;     (default) = "MiControl Face Unlock"
    ;     InprocServer32 (default) = "$INSTDIR\micontrol_facecp.dll"
    ;                    ThreadingModel = "Apartment"
    ;   HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Authentication\
    ;       Credential Providers\{E071A7CE-5D7F-4063-9A10-AE39AEC64EE8}
    ;     (default) = "MiControl Face Unlock"
    DetailPrint "  Registering micontrol_facecp.dll as Credential Provider (registry)..."
    WriteRegStr HKLM "SOFTWARE\Classes\CLSID\{E071A7CE-5D7F-4063-9A10-AE39AEC64EE8}" "" "MiControl Face Unlock"
    WriteRegStr HKLM "SOFTWARE\Classes\CLSID\{E071A7CE-5D7F-4063-9A10-AE39AEC64EE8}\InprocServer32" "" "$INSTDIR\micontrol_facecp.dll"
    WriteRegStr HKLM "SOFTWARE\Classes\CLSID\{E071A7CE-5D7F-4063-9A10-AE39AEC64EE8}\InprocServer32" "ThreadingModel" "Apartment"
    WriteRegStr HKLM "SOFTWARE\Microsoft\Windows\CurrentVersion\Authentication\Credential Providers\{E071A7CE-5D7F-4063-9A10-AE39AEC64EE8}" "" "MiControl Face Unlock"
    WriteRegDWORD HKLM "SOFTWARE\Classes\CLSID\{E071A7CE-5D7F-4063-9A10-AE39AEC64EE8}" "DisableModeless" 1
  ${EndIf}
  ; Ensure the face data directory exists (SYSTEM-writable).
  ; NSIS has no $PROGRAMDATA constant (3.11 warns "unknown variable" and the
  ; path silently degrades to "\MiControl\face" on the current drive), so read
  ; it from the environment.
  ReadEnvStr $0 "ProgramData"
  ${If} $0 == ""
    StrCpy $0 "$WINDIR\..\ProgramData"
  ${EndIf}
  CreateDirectory "$0\MiControl\face"
  DetailPrint "Face Unlock configured."

  ; ── Windows Firewall: deterministic rules (no "Allow access" prompt) ──────
  ; The app opens 0.0.0.0:9223 (MCP bridge WebSocket; now loopback-only, this
  ; rule covers older builds) and 0.0.0.0:53317 TCP+UDP (LocalSend receiver).
  ; With no matching rule Windows raises "Allow MiControl to communicate on
  ; these networks: Private / Public" — once per program path and profile, so
  ; every new build asked again (28 stale rules for target\debug\deps\...).
  ;
  ; Rules applied here:
  ;   1. delete every rule scoped to this exe (removes the Defer=User rules
  ;      created by the dialog — they are named after the binary description,
  ;      so deleting by name is not possible) → idempotent re-apply;
  ;   2. allow TCP 9223 + TCP/UDP 53317 on private,domain only, edge=no;
  ;   3. block everything else for this exe on public. The block rule is what
  ;      suppresses the dialog: Windows only asks when NO rule matches.
  ; Best effort by design: a firewall failure must never fail the install
  ; (the app works; it may only prompt again). The app re-applies the same set
  ; through util::firewall on every payload update.
  DetailPrint "Configuring Windows Firewall rules..."
  nsExec::ExecToLog '"$SYSDIR\netsh.exe" advfirewall firewall delete rule name=all program="$INSTDIR\micontrol.exe"'
  Pop $0

  nsExec::ExecToLog '"$SYSDIR\netsh.exe" advfirewall firewall add rule name="MiControl MCP (TCP 9223)" dir=in action=allow program="$INSTDIR\micontrol.exe" protocol=TCP localport=9223 profile=private,domain enable=yes edge=no'
  Pop $0
  ${If} $0 <> 0
    DetailPrint "  WARNING: MCP (TCP 9223) rule returned $0."
  ${EndIf}

  nsExec::ExecToLog '"$SYSDIR\netsh.exe" advfirewall firewall add rule name="MiControl LocalSend (TCP 53317)" dir=in action=allow program="$INSTDIR\micontrol.exe" protocol=TCP localport=53317 profile=private,domain enable=yes edge=no'
  Pop $0
  ${If} $0 <> 0
    DetailPrint "  WARNING: LocalSend (TCP 53317) rule returned $0."
  ${EndIf}

  nsExec::ExecToLog '"$SYSDIR\netsh.exe" advfirewall firewall add rule name="MiControl LocalSend (UDP 53317)" dir=in action=allow program="$INSTDIR\micontrol.exe" protocol=UDP localport=53317 profile=private,domain enable=yes edge=no'
  Pop $0
  ${If} $0 <> 0
    DetailPrint "  WARNING: LocalSend (UDP 53317) rule returned $0."
  ${EndIf}

  nsExec::ExecToLog '"$SYSDIR\netsh.exe" advfirewall firewall add rule name="MiControl (block public)" dir=in action=block program="$INSTDIR\micontrol.exe" protocol=any profile=public enable=yes'
  Pop $0
  ${If} $0 <> 0
    DetailPrint "  WARNING: public-profile block rule returned $0."
  ${EndIf}

  ; KDE Connect discovery (UDP 1716): the discovery socket binds the fixed
  ; protocol port (ephemeral binds were the recurring dialog — a moving port
  ; can never be covered by a deterministic rule).
  nsExec::ExecToLog '"$SYSDIR\netsh.exe" advfirewall firewall add rule name="MiControl KDE Connect (UDP 1716)" dir=in action=allow program="$INSTDIR\micontrol.exe" protocol=UDP localport=1716 profile=private,domain enable=yes edge=no'
  Pop $0
  ${If} $0 <> 0
    DetailPrint "  WARNING: KDE Connect (UDP 1716) rule returned $0."
  ${EndIf}

  ; Sweep the dev-artifact rules (`micontrol_lib-<hash>` under target\debug):
  ; every new test-binary hash used to add one more Allow rule (created by the
  ; firewall dialog while running cargo tests). Best effort, silent.
  ; -EncodedCommand (UTF-16LE base64): immune to the NSIS/PowerShell quoting
  ; collision that silently broke the literal -Command form.
  nsExec::ExecToLog '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -EncodedCommand RwBlAHQALQBOAGUAdABGAGkAcgBlAHcAYQBsAGwAUgB1AGwAZQAgAC0ARABpAHMAcABsAGEAeQBOAGEAbQBlACAAJwBtAGkAYwBvAG4AdAByAG8AbABfAGwAaQBiAC0AKgAnACAALQBFAHIAcgBvAHIAQQBjAHQAaQBvAG4AIABTAGkAbABlAG4AdABsAHkAQwBvAG4AdABpAG4AdQBlACAAfAAgAFIAZQBtAG8AdgBlAC0ATgBlAHQARgBpAHIAZQB3AGEAbABsAFIAdQBsAGUA'
  Pop $0
  DetailPrint "Firewall rules configured."

  ; ── Post-install service verification ───────────────────────────────────────
  ; `micontrol_face_svc.exe install` exits 0 as soon as SCM accepts the create
  ; — but if the service binary then fails to start (e.g. the FrameServer crash
  ; we fixed, or a locked DLL), the user sees a "successful" install with a dead
  ; service. Verify with `sc query` piped through findstr INSIDE `cmd /c`:
  ;   • run OUTSIDE cmd (direct nsExec) breaks — nsExec has no pipe semantics
  ;     and sc prints its usage text ("Invalid Option").
  ;   • run INSIDE `cmd /c`, the pipe is handled by cmd and the exit code of
  ;     the last command (findstr) is propagated to nsExec reliably.
  ; findstr returns 0 when it finds "RUNNING", 1 when it does not.
  DetailPrint "Verifying installed services..."
  ; Bridge check: sc query must return 0 (service exists).
  nsExec::ExecToLog '"$SYSDIR\sc.exe" query MiControlBridge'
  Pop $0
  ${If} $0 <> 0
    DetailPrint "  WARNING: MiControlBridge did not respond to sc (code $0)."
  ${Else}
    DetailPrint "  MiControlBridge present (sc query OK)."
  ${EndIf}
  ${If} ${FileExists} "$INSTDIR\micontrol_face_svc.exe"
    ; Give the service a moment to finish starting (models load at boot).
    Sleep 2500
    nsExec::ExecToLog '"$SYSDIR\cmd.exe" /c ""$SYSDIR\sc.exe" query MiControlFace | "$SYSDIR\findstr.exe" /i "RUNNING" > NUL 2>&1"'
    Pop $0
    ${If} $0 = 0
      DetailPrint "  MiControlFace is RUNNING."
    ${Else}
      DetailPrint "  WARNING: MiControlFace is not RUNNING after installation. Check logs at C:\ProgramData\MiControl\face\face_svc.log"
    ${EndIf}
  ${EndIf}
  DetailPrint "Service verification complete."

  ; Restaurar a escada de recuperação depois de todos os serviços terem sido
  ; instalados/recriados. O instalador elevado tem a permissão SCM necessária.
  ; Consultar SERVICE_NAME evita chamar `sc failure` para serviços opcionais ausentes.
  nsExec::ExecToLog '"$SYSDIR\cmd.exe" /c ""$SYSDIR\sc.exe" query MiControlBridge | "$SYSDIR\findstr.exe" /c:"SERVICE_NAME" > NUL 2>&1"'
  Pop $0
  ${If} $0 = 0
    nsExec::ExecToLog '"$SYSDIR\sc.exe" failure MiControlBridge reset= 86400 actions= restart/5000/restart/10000/restart/30000'
    Pop $0
    nsExec::ExecToLog '"$SYSDIR\sc.exe" qfailure MiControlBridge'
    Pop $0
  ${EndIf}

  nsExec::ExecToLog '"$SYSDIR\cmd.exe" /c ""$SYSDIR\sc.exe" query IoTSvc | "$SYSDIR\findstr.exe" /c:"SERVICE_NAME" > NUL 2>&1"'
  Pop $0
  ${If} $0 = 0
    nsExec::ExecToLog '"$SYSDIR\sc.exe" failure IoTSvc reset= 86400 actions= restart/5000/restart/10000/restart/30000'
    Pop $0
    nsExec::ExecToLog '"$SYSDIR\sc.exe" qfailure IoTSvc'
    Pop $0
  ${EndIf}

  nsExec::ExecToLog '"$SYSDIR\cmd.exe" /c ""$SYSDIR\sc.exe" query MiControlFace | "$SYSDIR\findstr.exe" /c:"SERVICE_NAME" > NUL 2>&1"'
  Pop $0
  ${If} $0 = 0
    nsExec::ExecToLog '"$SYSDIR\sc.exe" failure MiControlFace reset= 86400 actions= restart/5000/restart/10000/restart/30000'
    Pop $0
    nsExec::ExecToLog '"$SYSDIR\sc.exe" qfailure MiControlFace'
    Pop $0
  ${EndIf}

  DetailPrint "Hardware configuration complete."
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; ── Windows Firewall: remove every rule scoped to our exe ─────────────────
  ; Deletes the allow/block rules added by POSTINSTALL *and* any rule the
  ; firewall dialog created (all of them are keyed by the program path), so an
  ; uninstall never leaves orphan rules behind. Best effort.
  DetailPrint "Removing Windows Firewall rules..."
  nsExec::ExecToLog '"$SYSDIR\netsh.exe" advfirewall firewall delete rule name=all program="$INSTDIR\micontrol.exe"'
  Pop $0

  ; Remove desktop shortcut and startup entry (if they were created)
  Delete "$DESKTOP\MiControl.lnk"
  DeleteRegValue SHCTX "Software\Microsoft\Windows\CurrentVersion\Run" "MiControl"
  ; Also clean up old HKCU entry from previous currentUser installations
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "MiControl"

  ; Remove the elevated scheduled task
  nsExec::ExecToLog '"$SYSDIR\schtasks.exe" /delete /tn "MiControlElevated" /f'
  Pop $0
  DetailPrint "MiControlElevated task removed: $0"

  ; Remove the one-shot SYSTEM copy task + its .cmd (ACL fallback). Both are
  ; normally deleted inside POSTINSTALL; this covers an install interrupted
  ; mid-block. A SYSTEM task must not outlive the product, even an inert one
  ; (its trigger is disabled and only /run could fire it).
  nsExec::ExecToStack '"$SYSDIR\schtasks.exe" /delete /tn "MiControlIoTSvcFix" /f'
  Pop $0
  Pop $1              ; drain output (noise-free when the task is absent)
  ${If} $0 = 0
    DetailPrint "MiControlIoTSvcFix task removed."
  ${EndIf}
  Delete "$SYSDIR\MCIoTSvcCopy.cmd"

  ; Remove the autonomous bridge service (if present)
  nsExec::ExecToLog '"$INSTDIR\micontrol_bridge.exe" uninstall'
  Pop $0
  ${If} $0 = 0
    DetailPrint "MiControlBridge service removed: $0 (OK)"
  ${Else}
    DetailPrint "WARNING: MiControlBridge uninstall returned $0 (ignored if already removed)."
  ${EndIf}

  ; Remove the Face Unlock auth service + Credential Provider
  ${If} ${FileExists} "$INSTDIR\micontrol_face_svc.exe"
    nsExec::ExecToLog '"$INSTDIR\micontrol_face_svc.exe" remove'
    Pop $0
    ${If} $0 = 0
      DetailPrint "MiControlFace service removed: $0 (OK)"
    ${Else}
      DetailPrint "WARNING: MiControlFace remove returned $0 (ignored if already removed)."
    ${EndIf}
  ${EndIf}
  ${If} ${FileExists} "$INSTDIR\micontrol_facecp.dll"
    ; Remove the Credential Provider registry keys (replaces regsvr32 /u,
    ; which failed because the DLL has no DllRegisterServer).
    DeleteRegKey HKLM "SOFTWARE\Classes\CLSID\{E071A7CE-5D7F-4063-9A10-AE39AEC64EE8}"
    DeleteRegKey HKLM "SOFTWARE\Microsoft\Windows\CurrentVersion\Authentication\Credential Providers\{E071A7CE-5D7F-4063-9A10-AE39AEC64EE8}"
    DetailPrint "micontrol_facecp.dll Credential Provider unregistered"
  ${EndIf}

  ; Stop and remove the IoTService Windows service.  Only attempt delete if
  ; the service actually exists (avoids misleading "deleted" messages when it
  ; was never created — the app's self-healing path creates it on demand too).
  ; pipe inside cmd /c (not nsExec) so findstr's exit code is reliable.
  nsExec::ExecToLog '"$SYSDIR\cmd.exe" /c ""$SYSDIR\sc.exe" query IoTSvc | "$SYSDIR\findstr.exe" /c:"SERVICE_NAME" > NUL 2>&1"'
  Pop $0
  ${If} $0 = 0
    nsExec::ExecToLog '"$SYSDIR\sc.exe" stop IoTSvc'
    Pop $0
    Sleep 2000
    nsExec::ExecToLog '"$SYSDIR\sc.exe" delete IoTSvc'
    Pop $0
    DetailPrint "IoTSvc service removed: $0"
  ${Else}
    DetailPrint "IoTSvc service not present — skipping removal."
  ${EndIf}

!macroend
