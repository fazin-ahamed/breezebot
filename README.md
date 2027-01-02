# Breezy (Mastra)

Breezy rebuilt in TypeScript on Bun with [Mastra](https://mastra.ai). It replaces the Rust + Rig bot in `~/Documents/breezebot`. Same Slack app, same env names, same $25 monthly AI cap.

## What it does

- Chat in DMs, mentions, "breezy ..." and follow-ups in threads. Stays quiet on pauses ("breh one min") and side talk. "stop" cancels a running turn.
- Ask “can u tag Alex?” after mentioning Alex in the same thread. Breezy checks the account and channel membership before sending a single Slack mention. Ordinary replies cannot trigger pings.
- The owner can ask for a self-edit in a channel and follow up in that thread. Breezy tests the patch on Instabox and shows the owner a private preview. Only the owner can publish it with Open PR. Existing review and release rules still apply.
- Asks consent once. "opt out" forgets you.
- Memory: Mastra observational memory per thread, plus long-term facts with recall, correction and forgetting. Personal notes stay in DMs, channel notes in their channel.
- Reads what people attach: images, PDFs, Word, Excel and PowerPoint, code and text, canvases, voice and video transcripts, emails, forwarded messages and link previews.
- Slack: search, channel and thread reading, member activity, pins, bookmarks, reactions, emoji, canvases (including editing one section), posting with your click, reminders, recurring posts, quiet hours.
- With the bot scope `channels:join`, Breezy automatically joins an active public workspace channel when a direct request needs its history, threads, pins, bookmarks, files or project roster. It stays in the channel. General searches, metadata lookups and read-only jobs do not trigger joins. Private channels still require an invitation.
- Ask “compile a list of Phantom reviewers” or “who are the mentors for #forge?”. Breezy checks visible workspace groups, profiles, public posts and accessible channel lists. It separates self-reports from team contacts and links to the evidence. Public search uses the Slack event token or, for the owner's own requests, their verified search token. Without search it checks joined public channels and workspace groups.
- Audits: "audit me" in a DM goes through your Slack and writes a report; channels and members work too.
- Shortcuts: `!help` or `/breezy help` lists them. Reply ratings, reply style in the Home tab.
- Ask naturally or use `!skills` and `!skill taste`. Eleven built-in skills load on demand. Owner-taught steps (`!teach` or the dashboard) take precedence. See [trial results and feature gaps](TRIAL.md).
- Your own MCP servers, added from the Home tab. DMs only; anything not marked read-only needs your click.
- Read-only research, repository exploration, discussion summaries and a separate claim checker. Ask for background research in a thread or DM. Steps stream in Slack and appear in Work. Say `stop` in the original conversation to cancel your work.
- YSWS shop and program data refresh every 30 minutes. Prices carry dates, regions, source coverage and stale warnings. The unofficial Embassy tracker requires membership for automatic refresh. A scoped public search can supply partial results when the Slack event allows it.
- Public HTTPS page rendering, exact link navigation, screenshots, English voice synthesis, transcription, MP3 conversion and short GIF previews run in the existing Instabox VM. Only your own audio or video attached to the current message can be processed. No uploaded media goes to a speech service.
- GitHub: read repos, issues, PRs and checks; propose changes that need your click; watch issues, PRs, CI checks and deployments; your own account through device sign-in.
- Owner: Instabox VM workspace and commands, self-fix PRs, AgentMail, bans and limits, and the `/breezy admin` dashboard (overview, conversations, people, memory, work, skills, settings, logs, system).
- Anything sent or changed in someone's name needs their own button press.

## Audits and privacy

An owner audit of "me" in a DM uses `SLACK_OWNER_SEARCH_TOKEN` to search your public channels, private channels and DMs. That reads other people's messages too, and what it reads is sent to OpenAI to be summarised. People who opted out are left out. Everyone else can only audit public posts and channels they can already read. The dashboard shows counts and timings, never other members' words.

## Settings

Optional, in `/etc/breezy.env`: `LOGS_CHANNEL` (where moderation notices go), `OPT_IN_CHANNEL` (only its members can use Breezy), `BREEZY_SELF_TEST_COMMAND`.

## Running longer tasks

- In a thread, say `pause` and `resume` to restart a text request with read-only tools within 15 minutes. Foreground pauses live in RAM. A finished external action cannot be undone by pausing.
- Background jobs accept `pause job`, `resume job` and `steer job, use Rust instead`. Include the job ID for multiple jobs. Recent interrupted research can retry once. An uncertain Slack delivery stays interrupted for manual review.
- In an owner DM, sandbox commands return a handle after six seconds. Ask for the status, stop the process or request an output file up to 640 KB. The single VM runs one managed command at a time for up to five minutes. The limit on daily command time is 30 minutes. A running command reserves its full limit until checked.
- In a DM, ask to watch a grant price or program deadline. Watches compare public snapshots every 30 minutes for a week and send only changes.
- The dashboard's Conversations view breaks down input, cached tokens, output, calls and searches. Skills shows read-only drafts from repeated workflows endorsed by the requester and flags recurring failures. Eligible drafts can also enter the automatic release process. Delete a saved draft to remove it.

## Token and memory use

- Instructions are stable first, so OpenAI's prompt cache applies. Extra tools load only when needed.
- Routine questions use Terra by default. Sol handles more demanding work. Model and budget questions can be answered locally. The Instabox VM stays warm for 15 minutes after work on a run Breezy started.
- Every OpenAI call is reserved against the ledger before it is sent. Terra and Sol settle reported cache reads at the standard cached rate. Other input uses a conservative write estimate. Estimates can differ from provider billing.
- Standalone public web research and selected public docs share a five-minute cache. Explicit freshness requests bypass prior entries. Shared caching excludes Slack tools, private repositories and conversation transcripts.
- Code mode batches up to four validated read operations with local filtering, sorting, arithmetic and aggregates. Aggregates cover only the returned rows. The Nest process never evaluates generated code.
- Project context links only visible active facts by subject, tagged people, channel or repository. Prior tool transcripts are skipped on follow-ups. Current evidence and previous answers remain available.
- Memory: one minified bundle, `bun --smol`, a capped JS heap. Measured on a PC with offline stand-ins; Nest will differ a bit.

## Run and test

```sh
bun install
bun run typecheck
bun test              # offline, no Slack or OpenAI
bun run build
bun --smol dist/breezy.js --check-runtime
```

## Deploying to Nest

For a fresh Instabox VM, run `deploy/worker.sh` inside the existing Debian sandbox once. The current VM is already provisioned. Speech uses Piper with the Lessac English model and Vosk. The worker accepts up to 4 MB of input, processes the first 120 seconds and returns attachments up to 700 KB. Each non-owner has five browser or media actions per UTC day within the shared VM allowance. Chromium uses a fresh profile per request and only follows public HTTPS GET requests. No account sign-ins or form submissions.

```sh
NEST_SSH=fazin@hackclub.app NEST_KEY=~/.ssh/id_ed25519_nest deploy/nest.sh
```

The script checks the bundle on Nest before touching anything, backs up `/var/lib/breezy`, starts the new version on the same port and puts the old one back if the health check fails. `deploy/nest.sh rollback` goes back to the Rust bot; the old database is untouched.

The Slack app settings do not need to change.

## Automatic releases

After an owner deploy from a clean, published main checkout, run `deploy/install-controller.sh` with the same Nest settings. The service reads the deployed revision from a root-owned detached checkout in `/opt/breezy/source`. It edits a disposable copy on Instabox and opens a branch only after type checks, tests, build, startup, and a credential-free replay pass. It checks the Git tree against the tested snapshot. Replay bytes are a prompt-size proxy. The checks gate request size, elapsed time and memory without spending model tokens.

The optional root-only file `/etc/breezy-self.env` holds `BREEZY_RELEASE_TOKEN`. Use a fine-grained GitHub token limited to this repository with Contents and Pull requests set to read and write. Only PR publishing and release operations use it. Other tools retain their existing token.

A separate systemd timer checks the proposed revision every 30 seconds. Only the two files under `src/auto/` qualify. The controller validates read-only tool combinations and routing, prewritten prompt guidance, bounded settings, dashboard colors and radius, numeric TypeScript scoring and calculator functions with examples. Other source changes require an owner merge and manual deploy. The service cannot update the controller, tests, credentials, permissions or spending limits through this path.

The controller builds and tests the candidate under a separate account without network or production settings. It merges the pinned PR only when its parent still matches production. A mismatch after the merge prevents deployment. The service restarts with an atomically replaced bundle. A failed startup, restart, memory use over 220 MiB or at least three failing turns that make up at least 25% of traffic during the first 15 minutes reverts the running bundle and checkout. The GitHub merge stays in history. Fix or revert it on main, then perform an owner deploy and reinstall the controller to clear the hold.

Settings lets you disable releases, automatic PRs or hourly learning. Learning uses aggregate outcomes to select a read-only skill or a lookup hint at most once per day. Raw Slack messages stay out of the generated patch. Check the dashboard or `journalctl -u breezy-release.service` for rollout results. To stop the controller on Nest, use `systemctl disable --now breezy-release.timer`. Check the active service before manual maintenance.

## Remaining differences

- A separate sandbox per thread with background processes, as Gorkie has. The owner has a per-thread folder on the Instabox VM instead.
- Removing custom emoji, and an onboarding card for opt-in.
- GitHub sign-ins and paused schedules from the Rust bot were not carried over.

## Licence

Breezy’s source is MIT (see `LICENSE`). The bundled [Gorkie skill documents and data](assets/gorkie-skills/NOTICE) retain their [upstream license](assets/gorkie-skills/LICENSE). The dashboard fonts, Bricolage Grotesque and Figtree, are under the SIL Open Font License (`bun scripts/fonts.ts` rebuilds `src/admin/fonts.css`).
