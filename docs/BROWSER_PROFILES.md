# Rivet-managed browser profiles (Phase 2)

Status: **implemented + unit-tested at the launch/navigation boundary**;
manual WebView2 sign-in and process measurement on the pilot machine are still
outstanding.

## Shape

- `poc-browser` is a native WebView2 helper window launched by the cockpit. It
  is **not** an embedded pane in the local web UI. The user signs in to GitHub
  manually in that window.
- Profile directories live under `<data-dir>/browser-profiles/<device-id>-<student-id>`,
  outside every project workspace. They are opaque to Rivet: no cookie, token,
  password or profile database byte is read, exported, backed up, synchronized
  or sent to an agent.
- A file lock at `<data-dir>/browser-profiles/.active.lock` allows only one
  active helper on a device. Opening a second student's window returns a 409
  conflict until the first window is closed.
- Closing the window drops the WebView/context and releases every WebView2
  process. Repeated open/close cycles must not accumulate `msedgewebview2`
  processes.
- Navigation is restricted to `github.com`, `accounts.github.com` and
  `gist.github.com` over HTTPS.

## API

| Endpoint | Meaning |
|---|---|
| `GET /api/students/:id/browser-profile` | Per-device metadata, directory presence, active flag. `session_state` is always `unknown`: Rivet does not inspect the session. |
| `POST /api/students/:id/browser-profile/open` | Launch the helper for that student; refuses if another student's window is active. |
| `POST /api/students/:id/browser-profile/reset` | Refused while active; deletes the local profile directory and marks it `signed_out`. |

Browser session state and broker/API authorization state are deliberately
separate. A signed-in browser window does not imply a broker authorization, and
a broker authorization does not imply a signed-in browser profile.

## Memory and process budget (measured in the spike)

Target machine: Ryzen 5 5500U, 8 GB installed / **5.8 GB usable**, WebView2
runtime 158.0.4370.61.

| Scenario | `msedgewebview2` processes | Working set |
|---|---|---|
| One profile | 6 | ~562–600 MB |
| Two profiles at once | 12 | ~1131 MB |

Consequences baked into the design:

- Sessions are created on demand; only one window per device is allowed.
- Several concurrent profiles are not viable on this hardware.
- The helper is fully disposed on close rather than hidden or cached.

Manual smoke checklist for the pilot machine (not executable in this
environment):

1. Start `poc`, open a student profile, sign in to GitHub manually.
2. Close and reopen: sign-in persists for the same student/device directory.
3. Try to open a second student while the first is open: expect a conflict.
4. Close the window and confirm no `msedgewebview2` processes remain.
5. Reset the profile and confirm the directory is gone and status is
   `signed_out`.
6. Confirm no token appears in the cockpit database export, event journal or
   logs.

## Two-operator metadata synchronization (implemented)

Browser-profile status and operator-confirmed session state are emitted as
`browser_profile` events (event protocol v1, keyed by student id). The snapshot
contains ids/status/timestamps only — no cookies, tokens or profile bytes.
On the receiving operator, the event updates an existing local browser-profile
row for the same device; a row is never created from a remote event, so a
foreign profile can never be launched or copied. The WebView2 profile directory
itself is never synchronized, copied or backed up; the local directory and the
single-window lock remain authoritative.

Schema v14 adds `confirmed_session_state`, `session_confirmed_by` and
`session_confirmed_at` to `browser_profiles`. The operational `.data` database
remains on v11 until the full migration/restore procedure is validated.
