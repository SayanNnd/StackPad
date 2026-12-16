# ADR-012: Share running builds

Status: Accepted for implementation. Bundled binary verification, distribution details, and public smoke testing remain release gates.

## Decision

StackPad starts an owned tunnel from one selected loopback HTTP origin to a temporary public HTTPS URL. The user can copy the URL and send it to someone on another network. The site runs on the user's PC throughout the share. No local port alias is required.

Sharing is off by default and scoped to the current run. Show the detected local origin and who can connect next to **Share build**. Pressing that button is the explicit opt-in. If no eligible web origin is detected, show why sharing is unavailable. The proposed first release gives anyone with the link access; there is no visitor sign-in. Stop sharing shuts down the tunnel without stopping the site. Instance exit, restart, and app quit shut down the tunnel. Nothing starts automatically on a later run.

Place Share controls in the per-instance Project Detail inspector. Show the public URL only while the current tunnel is live, with Copy link and one-click Stop sharing. Include a cancellable startup state and a failure state with a recovery action.

Proposed provider: [Cloudflare Quick Tunnels](https://developers.cloudflare.com/tunnel/get-started/quick-tunnels/) using a pinned `cloudflared` bundled in the Windows installer and portable build. The user does not install a separate tool, configure a port, or create a provider account. Verify redistribution terms, binary provenance, and update ownership before bundling. Quick Tunnel URLs change with each share and Server-Sent Events are unsupported. Visitor email verification is outside the proposed direct-link flow.

## Tradeoffs

A third-party tunnel allows access across networks without router or firewall changes. The provider handles public HTTPS traffic. A detected local URL is a suggestion, not proof the selected port belongs to the instance. The share may expose any route the selected local service serves.

The share covers one HTTP origin. A browser request to a separate `localhost` API still addresses the visitor's machine. Verify a representative running build with its assets and same-origin API requests before marking the phase done.

Automated tests use a fake tunnel and do not call the provider. A public smoke test requires approval and uses a disposable site.

## Architecture and security review

### Compatibility and scope

Keep `stackpad-core` UI-free and network-free. Implement tunnel orchestration in `app`, behind an app-private `TunnelBackend` trait; tests use a fake. Do not change core public contracts or persist share state. The controller owns the share state keyed by `(instance_id, run_id, generation)`, independently of screens. IPC additions are additive and carry instance ID plus generation; every command rechecks that the instance is running, run ID matches, and its origin remains eligible. Events and snapshots carry the same identity so late events can be ignored.

Fail closed on loopback ownership. Eligible origins are HTTP URLs with a nonzero port and either exact textual `localhost`, literal `127.0.0.1`, or literal `[::1]`; reject all other hostnames and aliases. For `localhost`, connect only to the fixed candidates `::1` and `127.0.0.1`—never resolve DNS or consult the hosts file. Try `::1` first, then `127.0.0.1` as a deterministic fallback, within one bounded selection deadline. Defer ownership proof until each connected socket is available; select and pin only a candidate whose exact server-side established TCP tuple (not a listener row) Windows attributes to a live process in that instance's exact Job Object. An ownership mismatch, ambiguity, or failed proof is terminal, not a reason to try another candidate. Support both address families. Pin process handles while checking, reread live tuple and job membership as needed, and send no request bytes until verification completes. Continue on that same verified socket; never reconnect around the guard. For `localhost`, preserve the validated advertised HTTP `Host` as `localhost:<port>` even when the selected socket connects to a literal candidate. For literal origins, preserve their exact host form (IPv6 bracketed). Close on unknown, conflicting, or mismatched owner, invalidated run, quit, or resource limits. Reject LAN, mapped, scoped/zone, and non-loopback inputs. Keep core network-free; investigate narrowly scoped exact-job querying without changing a breaking core contract. This is not a security sandbox against malicious code running as the same user. Require local no-payload ownership/rebind regressions for both address families, including a supported real launcher whose child process serves the port.

Use only an approved pinned, bundled `cloudflared` executable resolved from the application resource directory, never PATH, project cwd, project config, shell, or user-selected executable. Define an app-owned fixed config and cwd; explicitly handle/disable default config discovery. Use explicit arguments for Quick Tunnel, `--no-autoupdate`, and `--metrics` bound to loopback only. Cloudflared source documents `--config`, `--no-autoupdate`, `--metrics`, and `--http-host-header`; exact behavior, especially local-origin Host override with a pinned Quick Tunnel, must be verified against the chosen binary. Null stdin. Pass only selected platform-required environment variables; exclude project environment, vault values, proxy variables, and secrets. Fail closed if missing or wrong pinned identity. No implicit startup or reconnect to an unverified target. Binary/hash/license/update ownership, packaging layout, actual download, and live smoke are release/network approval gates, not prerequisites for fake-backend tests after architecture approval.

Redirect stdout/stderr to a bounded isolated private log stream; never forward it to instance logs, saved logs, UI, or diagnostics. Parse only the provider announcement; reject duplicate, malformed, truncated, or overflowing announcements. Readiness is bounded by a fixed timeout and output/resource limits. Validate exactly HTTPS with DNS hostname, no userinfo, port, non-root path, query, fragment, or controls; require approved Quick Tunnel hostname suffix with label boundary. Check announced endpoint does not equal or resolve to a local/private endpoint. Mixed NXDOMAIN plus a validated nonlocal public answer is pending DNS propagation within the existing startup deadline; publish only after a fresh consistent result and existing origin proof. Store URL only in volatile live state; clear on stop, failure, exit, restart, quit, and cancellation. Do not log or persist it.

The tunnel sidecar uses its own app-owned kill-on-close Job Object, separate from project and helper jobs, assigned while suspended before resume; if assignment-before-execution cannot be guaranteed, do not launch. Explicit stop terminates and waits boundedly, then closes the job. Verify no sidecar or descendant remains after explicit stop, app crash/forced termination, and controller teardown, using a helper that spawns a child and reports both process identities; verify both exit and their test ports are released. A process/job guard belongs to controller state. Do not rely on frontend unload hooks.

Serialize start/stop per share key under controller ownership. Start allocates a monotonically increasing generation before spawning. Cancellation/stop marks that generation terminal, terminates any pending child, and awaits cleanup. Publish Live only if process is still alive, URL validated, and generation still current. Exit/restart invalidates the run before stopping its tunnel. All completion callbacks compare identity and generation before mutating state. Repeated stop is idempotent; stale callbacks cannot replace a newer share. Sharing is never restored after app restart.

### Web compatibility

Use an existing supported Node/Vite fixture, or add a minimal Node fixture with strict Host handling, an asset, and relative API. Verify requests arrive with the validated advertised Host: `localhost:<port>` for localhost origins, or the exact literal origin (including IPv6 brackets); reject unexpected Host values. Never edit projects, disable Host checks, or bypass project validation. Frontend assets and relative API use the public origin; localhost calls target the visitor. Fake provider is sufficient until binary setup approval. Require local no-payload ownership/rebind evidence in 12.2; separate-network public reachability and Stop evidence belong to 12.5.

### Work slices and gates for 12.2–12.5

- **12.2 start:** add origin eligibility and revalidation; fakeable backend; trusted resource resolver; isolated bounded output parser and strict hostname validation; consent-gated start; typed setup/start errors that leave the build running. Tests cover rejected origin classes, malformed/hostile output, missing executable, minimal environment, no inherited secrets/config, bounded output, and fake lifecycle. Release gate: maintainer accepts provider, binary pin, redistribution license, provenance, and update ownership before packaging.
- **12.3 stop:** controller-owned child/job and identity/generation state; explicit stop, cancellation, run exit/restart, quit, crash/job-close cleanup; deterministic race tests for cancel-vs-ready, exit-vs-ready, restart-vs-old-callback, repeated stop, and start-vs-stop. Verify process termination and port/link invalidation without public service.
- **12.4 UI:** explicit consent and access notice beside detected origin; Off/Starting/Live/Failed; validated URL only, Copy and Stop; stale instance/navigation protection; keyboard and reference/minimum/normal sizing. Test IPC validation and controller first; browser/native UI checks; never put URL in durable storage.
- **12.5 verification:** full workspace checks and warning-free build, native UI and real-stack checks, plus separately approved disposable-site public test from a genuinely separate network. Prove page/assets and same-origin API load; prove Stop ends access. Clean installer and portable smoke must each resolve and launch exact bundled binary with no PATH/install prerequisite. Record binary version/hash, provenance, license/notice, pin/update procedure, package layout, evidence, and blocked checks. No automated test requires network or credentials.

Existing packaging entry point is `app/tauri.conf.json` (bundle currently inactive); the plan also promises installer and portable ZIP, but no release packaging workflow was found in the inspected repository. Release packaging path, exact resource layout, binary/hash/license/provenance, and pin/update owner require later release/network approval; they do not block fake-backend work after architecture approval. Do not add or download a binary before that approval.

Independent review accepted the relay, exact Job Object ownership check, and sidecar containment design subject to the stated tests. Verify the pinned Quick Tunnel binary's config discovery, metrics binding, and local-origin Host override before release.

### Approved Windows launch refinement

The first launcher implementation briefly creates inheritable output handles in the desktop process and assigns the job after process creation. An unrelated child could inherit a handle during that window, or an assignment failure could leave a suspended process outside the job.

Atomically create a suspended copy of the same bundled executable inside the private job. It never runs code. Duplicate only the output writer and null input into that process, then use it as the sidecar's explicit handle source. The desktop handles stay non-inheritable. Confirm job membership and end the suspended copy before resuming the real sidecar. If Windows rejects the required job or inheritance setup, sharing fails and the build keeps running. No fallback launch.

### Approved workspace cleanup

Create the private config workspace atomically relative to the leased directory in the true local Windows namespace. Keep the created directory and config identities through cleanup. Delete only the config and empty directory StackPad created; if unexpected files remain or Windows cannot confirm ownership, leave them in place.
