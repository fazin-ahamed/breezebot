# Gorkie audit and Breezy roadmap

I compared [Gorkie at e48e66f](https://github.com/techwithanirudh/gorkie/tree/e48e66fcece847957f0247f38222663dec6dff16) with Breezy's Rust implementation. This is a source review. Neither bot has been scored against the other on the same workload.

- **When to answer.** Gorkie's [participation check](https://github.com/techwithanirudh/gorkie/blob/e48e66f/src/mastra/chat/gate.ts) considers recent messages and skipped turns. Breezy filters acknowledgments and direct replies to others locally. It asks for one-time, revocable workspace consent on first use and skips bystander invitations. After approval, the previous requester can continue directly without a mention. For ambiguous group replies, Decisions sees the latest answer, the new message and a short excerpt of eligible intervening replies. A bare mention in a thread looks for the requester’s unanswered question and any accompanying GitHub link. Owners can measure mistakes on labeled examples with `!tune`.
- **Leaving a thread.** Gorkie's [leave tool](https://github.com/techwithanirudh/gorkie/blob/e48e66f/src/mastra/tools/slack/leave-thread.ts) unsubscribes and records a cutoff. Breezy recognizes an explicit request locally, stops following that thread and checks the state again before posting a pending answer. A direct mention brings it back. `!forget` clears the requester's history separately.
- **Shared context and approvals.** Gorkie's [engineering backlog](https://github.com/techwithanirudh/gorkie/blob/e48e66f/TODO.md) raises the risk of shared conversation history steering privileged tools. Breezy checks the signed workspace and sender in code. Public GitHub reads are available in threads. Repository writes and arbitrary VM commands require an owner DM. Only the owner can use the pinned VM to search a public repository. The owner can request a private, linked digest of a tagged member’s public posts directly in a thread. A model cannot authorize actions or supply the caller's identity.
- **Scope and operations.** Gorkie offers a wider tool set, including delegated work and per-thread sandboxes. Breezy uses one Rust service, SQLite, one owner-controlled VM and a monthly spending estimate. Its learning loop adjusts response preferences and the participation threshold. Changes to source code still go through review and deployment.

## Low-footprint features on the current Slack install

- Direct thread searches, link lists, question lists, personal bookmarks and one-time DM reminders use existing scopes. These tools work even when the AI budget is exhausted.
- Ordinary follow-ups queue per thread and use the latest exchange and an older exchange when keywords match. Live Slack backfill follows up to four pages of 60 messages and keeps up to 30 eligible rows within 9,000 characters. It marks partial samples and exposes a read tool for more detail. The three-second history timeout falls back to the existing conversation. Channel details and permalinks use Slack read tools. Deep work retains the bounded conversation. Thread recaps reuse matching results for 15 minutes after checking fresh Slack data.
- Idle workers skip CI receipts when there are no watches. SQLite holds cancellation handles in memory. Diagnostics stream feedback and call data one row at a time and show local lookups, recap reuse, routing tokens and reminder errors.
- The deploy script checks system SQLite and IANA time zones on Nest before replacing the live binary. The reinstalled app grants canvas write, file read, agent and public search permissions. Slack search still requires a valid event token and workspace eligibility.

## Rig and request size

The Rust runtime uses Rig's agent state machine and OpenAI codec with the existing budgeted transport. Direct tool matches skip discovery. Ambiguous Slack requests can load two readers on demand. Only the signed requester can authorize an action. Tool discovery never exposes write access. Terminal model turns omit tool schemas. Read results, call IDs and encrypted reasoning items stay paired.

The offline `rig_request_footprint` test exercises a channel lookup, history, a link, a skill, a combined request and a plain question. Both versions sent 11 synthetic requests. The serialized JSON went from 26,807 to 18,644 bytes. With `tiktoken` 0.14.0 and `o200k_base`, the totals were 5,749 and 4,224 tokens. These estimates include JSON syntax and exclude model outputs. They measure prompt overhead for this fixture only. Production billing and answer quality require separate checks.

Run `cargo test --locked rig_request_footprint -- --nocapture` to print the synthetic requests. Each line beginning with `wire` contains the case name, request number and compact JSON. The local release binary grew from 5,081,104 to 7,440,472 bytes on this machine. Runtime memory on Nest has not been measured.

## Owner console and agent workflows

The owner can manage jobs, schedules, skills, limits and service state at [the Nest console](https://breezy.fazin.hackclub.app/admin). Sign in using `/breezy admin`. [The usage guide](README.md#working-with-breezy) covers persistent DM jobs, local exports, memory, skills, channel summaries, browser reading and issue investigation.

The worker plans up to two read-only subtasks and checks the findings in a final pass. It cannot execute generated commands. Website reading stays within one public HTTPS origin. Feedback can restore a previous style. Source changes go through an explicit repository preview and owner approval. Configure `BREEZY_TEST_COMMAND` for repository-specific tests. Default VM comparisons check whitespace and parse supported source files. Repository tests still require a configured command.

## Conversation and memory

- Personal and thread note searches can fall back to semantic matching when keywords miss. The Rust implementation uses a temporary vector cache, SQLite source records and the existing memory budget. A live synthetic paraphrase test covers the embedding provider. DM image follow-ups reuse an excerpt only after rechecking Slack file ownership.
- Member DMs use signed sender attribution and a one-use preview, following [Gorkie's Slack messaging flow](https://github.com/techwithanirudh/gorkie/blob/e48e66fcece847957f0247f38222663dec6dff16/src/mastra/tools/slack/post-message.ts). Delivery, replay, identity changes, limits and recipient opt-out are tested against simulated Slack responses.

Breezy uses [Gorkie’s shared-thread approach](https://github.com/techwithanirudh/gorkie/blob/e48e66fcece847957f0247f38222663dec6dff16/src/mastra/prompts/slack.ts) with a four-exchange window, separate signed actors and a private preference store. The [voice reference](https://github.com/techwithanirudh/gorkie/blob/e48e66fcece847957f0247f38222663dec6dff16/src/mastra/prompts/personality.ts) informed shorter replies. Breezy uses English and keeps Slack mentions inert. Feedback is conversational. Personal memory has a private view in Slack Home. The owner can edit the public bio and monitor aggregate learning and read-tool counts without access to personal notes.

The channel reader follows paged history and opens relevant replies. It also accepts a thread permalink and handles scoped follow-ups. A Slack rate limit pauses the affected conversation method across concurrent runs. The member feedback queue, correction handling and reversible context compaction run locally. The owner can see trial status and feedback without exporting other members’ messages.

## Current deployment

Breezy distinguishes a Slack account tag from a name search, following [Gorkie’s account lookup](https://github.com/techwithanirudh/gorkie/blob/e48e66fcece847957f0247f38222663dec6dff16/src/mastra/tools/slack/get-user.ts). It uses a short-lived name cache and leaves out contact information. The [usage guide](README.md#everyday-requests) covers the new controls.

- Project memories stay in DMs. Active threads can preserve short decisions, blockers and next steps for 30 days, with author corrections and removal. Conversation context is shared within its thread. Private channel research requires verified membership and delivery in the same channel or the requester's DM. Results bypass shared memory.
- Research and coding steps run sequentially with separate inputs. A verification step reconciles findings when needed. Each checked proposal permits at most one corrective attempt before review.
- The owner can compare the running source index with the GitHub default branch, review a spending diagnosis, and publish or roll back changes to skills and reply strategy. Breezy automatically trials small changes to reply style and thread participation when feedback or held-out examples show a gain. The owner can disable trials or undo a change. Code deployment stays manual.

## Release audit

| Area | Implemented | Verification and limits |
| --- | --- | --- |
| Slack | Progressive updates for longer standard and deep answers, cancellation, per-person consent, thread controls, cited summaries and saved decision records | Local Slack fixtures and live OpenAI calls. Coverage counts lines containing an in-range citation. It does not verify that the source supports the claim. |
| GitHub | Repository browsing, PR review, exact changes in up to three files, pinned before/after checks, fresh approvals, draft PR check watches | Live two-file preview on the VM with JSON parsing and whitespace checks. Mock GitHub writes verify matching tree IDs before branch creation. CI watching requires Checks read access. |
| Instabox | One pinned VM, per-thread directories, job status and cancellation, daily runtime accounting and pause after wake | Verified the VM returned to pause. Processes are bounded jobs sharing one OS user. |
| Research | Public channel filters, comparison of cited Slack excerpts, opt-in saved records with corrections and deletion | Live channel-filtered search. Wider public search requires the optional Slack permission. |
| Workspace | Owner-approved plain-text publishing, canvas creation and append, member text and screenshot attachments on DMs and mentions | Live channel preview discarded without delivery. Canvas writes and file imports require the corresponding Slack scopes. |
| Automation | Timezone-aware cron, interval and daily schedules, overnight quiet hours, ten-run history, backoff and failure alerts | Automated checks include daylight-saving transitions. Production schedules stay under owner control. |
| Governance | Optional membership opt-in, moderator limits, audit events, per-member monthly ceilings, emergency stop | Tested actor isolation, atomic reservations, moderator limits, blocked approvals and stop recovery. |
| Quality | Feedback-based styles, held-out reply threshold tuning, dashboard latency percentiles and a 30-case evaluation | A Gorkie run with equivalent credentials and workload is still outstanding. |

## Reproduce the evaluation

Run the following from the repository root. The first command calls OpenAI using synthetic prompts and mocks Slack. It uses an isolated database, so its small cost is outside the deployed estimator.

```sh
cargo test --locked live_eval -- --ignored
python3 eval/score.py target/breezy-eval.json
```

The [case list](eval/cases.tsv) has 12 follow-up decisions after consent, eight public or owner skill choices and ten short answers. The [sample run](eval/breezy-sample.json) passed all 30. Short answers had a median of 1.98 seconds and a 95th percentile of 3.753 seconds. The ten answers averaged about $0.00063 in estimated AI costs per pass. These are small prompts with substring checks and no Slack network delay. They cannot predict success on larger coding tasks.

To compare another run, pass both JSON files to [the scorer](eval/score.py). Use one row per case with the same one-based ID, normalized output, elapsed milliseconds and estimated microdollars. Use the same prior answer for participation tests, “Use a bounded work queue to avoid overwhelming the worker.” For routing, map equivalent actions to the case labels. Do not substitute a different model for Gorkie's gateway and call the result Gorkie.

## Further validation

Verify the remaining optional integrations with dedicated credentials. Test actual file delivery and Home settings in Slack. Measure both bots on independently reviewed multi-file bug fixes, citation accuracy and false replies in busy threads. Evaluate streaming time to first useful text separately from final latency. Keep any GitHub pushes and cross-channel publication under explicit owner approval.
