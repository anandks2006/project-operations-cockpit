# GitHub App + Device Flow

Rivet uses a **GitHub App** for student authorization and **Device Flow** as the
authorization UX (no callback server). This is a project decision; the App must
have Device Flow enabled in its GitHub settings.

## Configuration

On the broker host (`poc-broker`):

```
RIVET_GITHUB_APP_CLIENT_ID=<GitHub App client id>
RIVET_GITHUB_APP_CLIENT_SECRET=<only if the App requires it>
RIVET_BROKER_DATA_DIR=<broker data directory>
```

The broker stores student user access/refresh tokens in the OS credential store
under the `RivetBroker` namespace (`student:<student-id>:<account-id>`), never in
its SQLite database, the operator databases, event payloads, logs, diagnostics,
exports or MCP context.

## Flow

1. An operator registers the student and records the GitHub username.
2. The cockpit asks the broker to start authorization with the candidate numeric
   account id.
3. The broker requests a device code from GitHub using the App client id and
   returns the verification URL + user code to display.
4. The student completes authorization directly on GitHub.
5. The broker polls at GitHub's interval (handling `slow_down`, denial, expiry and
   rate limits).
6. On success the broker calls **authenticated `GET /user`** with the resulting
   token. The immutable numeric id and current login from that response are the
   only authority for binding.
7. If the authenticated id differs from the requested/candidate id, the
   authorization is refused, audited, and the token is discarded.
8. If the student is already bound to another account, the broker refuses until
   an operator performs an explicit, audited `reassign` action.

## Security considerations

- **A public `/users/{login}` lookup is never proof of ownership.** It may only
  produce a candidate. Binding requires an authenticated token.
- Device Flow user codes can be phished. Show the code and URL from the broker
  response; never ask for a password in Rivet.
- No password login is automated, and no MFA/CAPTCHA is bypassed.
- Tokens stay in the broker. Operator clients receive metadata only.
- Git access is a one-time, two-minute lease, redeemable once, and only for an
  explicitly granted repository (matched by name **and** immutable repository and
  owner ids).
- Every broker action is audited with operator, student, project, repository,
  operation and outcome.
- Revocation deletes the stored credential and marks the student revoked.
- Rate limits are respected; a rate limit is not treated as a credential failure.

## Required GitHub App permissions

The exact permission set must be validated against the real App before any write
operation. Intended operations and the permissions to verify:

| Operation | Permission to validate |
| --- | --- |
| Read profile / immutable account id | Metadata: read (user identity) |
| Repository discovery | Metadata: read; Contents: read |
| Clone / fetch | Contents: read |
| Commit / push | Contents: write |
| Create a personal repository | To validate (Administration / repository creation capability) |
| Issues | Issues: read/write |
| Pull requests | Pull requests: read/write |
| Actions | Actions: read (write only if required) |

Do not request more than the validated set.

## Status

Broker device-flow orchestration and authenticated binding are **mock-tested**
(`crates/poc-broker`). No live GitHub App authorization has been performed in
this environment, and the final permission set is not yet live-validated.
