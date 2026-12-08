# The conversation gateway will not start — diagnosis

Date: 2026-08-06 01:30 EDT
Updated: 2026-08-06 06:40 EDT — patches 1 and 2 are applied; see "Status" at the end.
The cause is unchanged and still live: `goals.md` has now been unreadable for fifteen hours.
App under diagnosis: `/Applications/E.E.V.E.E.app/Contents/MacOS/eevee-desktop`, PID 27467, started 01:06:53 (still running — not restarted, not rebuilt).

## Verdict in one sentence

`vault::load()` parks forever in `read_dir()` on `~/Documents/Obsidian Vault/Eevee/projects`
because macOS is holding an unanswered privacy decision over `~/Documents` for this app after
the 01:06 reinstall — and that call sits on the caller's own thread, ahead of the 2-second
deadline the rest of the module is built around, so `hermes_gateway_connection` never reaches
the line that spawns the gateway.

The gateway process is never started. It is not slow, not crashing, not out of credits.

## The blocked call, live, right now

`sample 27467 3` on the running app. Two `tokio-rt-worker` threads are wedged in this stack
(reached from a Tauri IPC command — i.e. `hermes_gateway_connection`):

```
2338 Thread_4233307: tokio-rt-worker
  ...
  2338 tauri::ipc::InvokeResolver$LT$R$GT$::respond_async_serialized_inner::...
    2338 eevee_runtime::vault::load::h3b88ab842a445ad2  (in eevee-desktop) + 104
      2338 eevee_runtime::vault::load_from_within::h071c1d537eed4df0  (in eevee-desktop) + 168
        2338 std::sys::fs::read_dir  (in eevee-desktop) + 120
          2338 __opendir2  (in libsystem_c.dylib) + 44
            2338 open$NOCANCEL  (in libsystem_kernel.dylib) + 64
              2338 __open_nocancel  (in libsystem_kernel.dylib) + 8
```

Alongside them, six leaked `vault-read` threads parked in `open()` on the same vault — these are
the *abandonable* reads doing exactly what they were designed to do (leak a thread rather than a
session). Their existence is independent proof that `open()` on this vault hangs for this process:

```
2338 Thread_4234771: vault-read
  ...
  2338 std::fs::read_to_string::inner  (in eevee-desktop) + 192
    2338 std::sys::fs::unix::File::open_c  (in eevee-desktop) + 268
      2338 open  (in libsystem_kernel.dylib) + 64
        2338 __open  (in libsystem_kernel.dylib) + 8
```

Counts from the sample: 16 `tokio-rt-worker` threads exist, **2 are permanently consumed**,
6 `vault-read` threads leaked.

## The path, and why it is gated

`~/Library/Application Support/obsidian/obsidian.json` names the open vault:

```
True /Users/connorrivera/Documents/Obsidian Vault
```

so `vault::folder()` resolves to `/Users/connorrivera/Documents/Obsidian Vault/Eevee`, inside
`~/Documents` — `kTCCServiceSystemPolicyDocumentsFolder`. The files there carry the
`com.apple.macl` xattr, the per-app TCC grant marker:

```
-rw-r--r--@ 1 connorrivera  staff  - 1221 Aug  4 15:32 README.md
	com.apple.lastuseddate#PS	  16
	com.apple.macl	  72
	com.apple.provenance	  11
```

It is local APFS (`/dev/disk3s5`), not iCloud and not a network mount, and this shell reads the
same directory instantly — so the hang is authorization for *that process*, not the filesystem.

The trigger is the reinstall. The bundle was replaced at 01:06:30:

```
drwxr-xr-x@ 3 connorrivera  staff  96        Aug  6 01:06:30 2026 /Applications/E.E.V.E.E.app
-rwxr-xr-x@ 1 connorrivera  staff  66994192  Aug  6 01:06:31 2026 .../MacOS/eevee-desktop
```

Ad-hoc signing changes the CDHash on every build, so every grant pinned to it reverts to
undetermined. `ui.log` shows the sibling symptom of the same revocation, still unanswered:

```
1785994073 [ui] retrying the microphone
1785994073 [wake] waiting for the microphone prompt — answer it and she arms herself
1785994073 [ui] asking for the microphone
```

This is the failure mode `READ_DEADLINE` already documents, from the previous reinstall:

> `read_to_string` on a path macOS is holding a privacy decision over does not fail: it parks in
> `open()` in the kernel and stays there. On 2026-08-05 the 15:43 reinstall revoked every grant
> … every deputy that tried to read her goals hung building its prompt.

## Why the deadline does not save it

`load_from_within` spawns the three injected reads into abandonable threads, then — **before any
`recv_timeout`** — calls `project_note_paths(folder)` on the calling thread, which does a bare
`std::fs::read_dir`. `read_dir` is an `open()` on the directory. The `due` deadline is never
reached, so the whole abandonable design is bypassed by the one call that lists the folder.

`crates/eevee-runtime/src/vault.rs:304-306` even claims the opposite:

```rust
    // Same abandonable read as above, same deadline, same honest reporting of
    // anything unreadable.
    let project_reads: Vec<_> = project_note_paths(folder)
```

The reads are abandonable. The *listing* that produces them is not. That is the whole bug.

## Why "ensuring her gateway" times out with nothing in any log

`text_turn.rs:299-320` gives the gateway 60s (`GATEWAY_START_TIMEOUT`) and calls
`hermes_gateway::hermes_gateway_connection`. That function's prologue at
`hermes_gateway.rs:3370` is `let vault = eevee_runtime::vault::load();` — which never returns.

Execution therefore never reaches `hermes_gateway.rs:3300`,
`conversation_tools::start_for_gateway(&app)`, the only caller of `conversation_tools::start`,
which mints a `fr-<12hex>.sock` in `$TMPDIR` and never deletes it. Those socket files are a
perfect audit trail of "we got as far as spawning the gateway", and they are **absent for both
failures**:

```
Aug 5 18:00:26  fr-e5268e2a7f75.sock
Aug 5 18:17:47  fr-a4ddb99f5d7d.sock     <- success
Aug 5 18:29:02  fr-2219967ff30b.sock
...
Aug 6 00:07:06  fr-6e9969037922.sock
Aug 6 01:06:21  fr-860cedc3c624.sock
```

No socket at 18:07:18 and none at 00:47:24 — the two `[text-turn] her gateway did not come up in
time` moments. `claude_gateway.log` agrees: no `serving on 127.0.0.1:...` line was ever written in
either window, so the Python child was never spawned at all.

The 90s vs 60s mismatch between `HERMES_READY_TIMEOUT` and `GATEWAY_START_TIMEOUT` is real but is
**not** this bug: a healthy cold start takes under one second (`[text-turn] ensuring her gateway`
at 1785968267 → `serving on` at 1785968267 → `gateway up` at 1785968267).

## The correlation that names the cause

| time | event |
|---|---|
| 1785967581 | `[ui] asking for the microphone` (grant revoked by reinstall) |
| 1785967638 | `[text-turn] ensuring her gateway (70 chars)` → wedges in `read_dir` |
| 1785967698 | `[text-turn] her gateway did not come up in time` |
| 1785968265 | `[wake] microphone granted to the app` ← **the owner answered the prompt** |
| 1785968267 | `[text-turn] ensuring her gateway` → `gateway up` (+ `fr-a4ddb99f5d7d.sock`, + `serving on`) |

Two seconds after a human cleared the pending consent, the parked `open()` returned and the
gateway started instantly. The same shape repeats at 00:47:24, except nobody was awake to click,
so it stayed wedged.

## Second-order damage

Each wedged attempt permanently consumes a `tokio-rt-worker`. There are 16; 2 are already gone.
After roughly a dozen more gateway attempts the entire Tauri async runtime starves and *every*
async command in the app stops responding, not just the text door.

## Status: BLOCKED — needs a rebuild

There is no runtime or state fix. Nothing is stale, no lock file, no orphan process holding a
port, no missing directory. The two available levers are both off-limits here:

- `EEVEE_VAULT_DIR` is read live inside `folder()`, but it cannot be set in an already-running
  process from outside.
- Restoring the grant means changing a macOS privacy setting, which needs the owner's own click.

**What unblocks her right now, by hand:** answer the pending prompts, or
System Settings → Privacy & Security → Files and Folders → E.E.V.E.E. → enable Documents, and
Privacy & Security → Microphone → E.E.V.E.E. The already-wedged threads stay wedged, so the app
does need a restart afterwards to reclaim them — but the door works again the moment the grant
lands.

## The patch

> **1 — APPLIED**, as `a93df53` at 01:54, in the shape described below (the helper is
> `project_note_paths_within(folder, due)`). The running binary is dated 01:53, one minute
> earlier, so it is the build this landed in.
>
> **2 — APPLIED** at 06:40, and it was worse than recorded here: the same inversion existed
> one layer further out. See §2 below.
>
> **3 — still open.** `vault::load()` still runs on a tokio worker inside the async command
> body.

### 1. `crates/eevee-runtime/src/vault.rs` — put the listing behind the same deadline

Replace lines 304-323:

```rust
    // Same abandonable read as above, same deadline, same honest reporting of
    // anything unreadable.
    let project_reads: Vec<_> = project_note_paths(folder)
        .into_iter()
        .map(|path| {
            let label = path
                .file_name()
                .map(|name| format!("projects/{}", name.to_string_lossy()))
                .unwrap_or_else(|| "projects/?".to_string());
            let (finished, arrived) = mpsc::channel();
            let reading = path.clone();
            std::thread::Builder::new()
                .name("vault-project-read".into())
                .spawn(move || {
                    let _ = finished.send(std::fs::read_to_string(reading));
                })
                .ok();
            (label, arrived)
        })
        .collect();
```

with:

```rust
    // Same abandonable read as above, same deadline, same honest reporting of
    // anything unreadable — and that has to include the LISTING, not just the
    // files it names.
    //
    // `read_dir` is an `open()` on the folder, and `open()` on a path macOS is
    // holding a privacy decision over parks in the kernel exactly as
    // `read_to_string` does — the hazard READ_DEADLINE above was written for.
    // This call sat on the caller's own thread, ahead of every `recv_timeout`
    // below, so the deadline could never be reached: on 2026-08-06 one
    // unanswered Documents prompt after a reinstall wedged
    // `hermes_gateway_connection` forever and the owner could not type to her
    // at all. The three documents degraded gracefully; the folder listing took
    // the session down with it.
    let listing = {
        let folder = folder.to_path_buf();
        let (finished, arrived) = mpsc::channel();
        std::thread::Builder::new()
            .name("vault-project-list".into())
            .spawn(move || {
                let _ = finished.send(project_note_paths(&folder));
            })
            .ok();
        arrived
    };
    let project_paths = listing
        .recv_timeout(due.saturating_duration_since(Instant::now()))
        .unwrap_or_default();

    let project_reads: Vec<_> = project_paths
        .into_iter()
        .map(|path| {
            let label = path
                .file_name()
                .map(|name| format!("projects/{}", name.to_string_lossy()))
                .unwrap_or_else(|| "projects/?".to_string());
            let (finished, arrived) = mpsc::channel();
            let reading = path.clone();
            std::thread::Builder::new()
                .name("vault-project-read".into())
                .spawn(move || {
                    let _ = finished.send(std::fs::read_to_string(reading));
                })
                .ok();
            (label, arrived)
        })
        .collect();
```

A test worth adding beside the existing FIFO test: point `load_from_within` at a folder whose
`projects` entry is a FIFO (or any path whose `open` blocks) and assert it returns within the
deadline rather than hanging. The current suite covers the files and not the folder, which is
precisely why this shipped.

### 2. `apps/desktop/src/text_turn.rs` — say which stage died — **APPLIED 06:40**

`GATEWAY_START_TIMEOUT` at line 58 is 60s while `HERMES_READY_TIMEOUT` is 90s
(`hermes_gateway.rs:21`); a genuinely slow cold start reports "did not start" while the child is
still legitimately booting. Raise the client's patience above the child's budget, and — more
usefully — have the abandoned ensure log where it actually died. Today the failure line is
identical whether the vault hung, the prompt failed to compose, or Python never spawned, which
is the reason this took a thread sample to find rather than a log read.

**What was actually found on applying it.** The inversion was not one hop, it was two, and the
second was never noticed because nobody added the numbers up:

| layer | patience | budget of the layer beneath | verdict |
|---|---|---|---|
| Claude child ready file | — | — | — |
| `GATEWAY_START_TIMEOUT` | 60s | `HERMES_READY_TIMEOUT` 90s | **inverted** |
| `CLIENT_READ_TIMEOUT` | 280s | 60 + 240 = 300s | **inverted** |

`CLIENT_READ_TIMEOUT`'s own comment said it was "slightly longer than the server's own reply
timeout", and against `TURN_REPLY_TIMEOUT` alone it was — but the server spends
`GATEWAY_START_TIMEOUT` *and then* `TURN_REPLY_TIMEOUT`, in sequence, on one text. In the worst
case the CLI hung up twenty seconds before the server could deliver its honest timeout error,
which is exactly the race that constant exists to prevent.

A third defect, in the same six lines: the doc comment above `GATEWAY_START_TIMEOUT` describes
the reply timeout ("after the prompt is acknowledged … a text can legitimately start real tool
use"). It belongs to `TURN_REPLY_TIMEOUT`, which had no doc at all. Whoever added the gateway
constant put it above the wrong line, and that is plausibly how 60 got chosen: the number was
written under a comment about a different thing.

Both hops are now derived rather than written out, so they cannot drift apart again, and both
relationships are pinned by `const _: () = assert!(…)` — drift is a build error, not a 4am
mystery. Verified by inverting `GATEWAY_START_TIMEOUT` back to a literal `60` and confirming the
build fails with `error[E0080]: evaluation panicked: the text door must outwait the gateway it
is waiting on`, then restoring it. `cargo check` clean, `cargo test -p eevee-desktop --lib`
green.

The failure line now names the elapsed budget and says the start was *abandoned and is still
running*, rather than implying the attempt is over. Full stage attribution from inside
`hermes_gateway_connection` is still not there — that needs instrumentation in the callee and is
left open.

### 3. Optional, worth considering — APPLIED 2026-08-07

`vault::load()` and `session_core_files()` ran inside the async command body on a tokio runtime
worker. Any blocking call there costs a worker permanently. Moving the prompt composition into
`spawn_blocking` bounds the blast radius of the next call that parks.

Landed in commit 27364b5; the reads now sit behind `spawn_blocking` in `hermes_gateway.rs`
(the session-instruction path and the typed-turn facts path). This section is kept as the record
of why, not as work outstanding.
