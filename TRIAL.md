# Breezy and Gorkie, 2 January 2027

The first trial below used a local build of Breezy’s Mastra service. See the 0.4 update for the subsequent rollout. The pre-trial bundle matched the running Nest bundle. The trial used real OpenAI models with synthetic Slack and GitHub fixtures, a temporary database and no delivery credentials. No Slack messages, live deploys or VM operations were part of the paid trial.

## What the trial showed

The January sample on Nest contained 16 Terra turns and 9 Sol turns. The previous router sent even short questions with a question mark, a mention or a link to the main model, which is configured as Sol. Longer replies and tool use also made the model label more visible. Background calls, including memory work and reply decisions, are separate from these turn counts.

The new router uses Terra for everyday requests, Sol for complex work and medium reasoning for difficult debugging and design. Budget pressure can move moderate tasks to Terra. Neither routing nor the skill matcher makes a separate model call.

- On five synthetic cases per model, both handled the rates calculation, dated follow-up, changed deadline, storage decision and scheduler race. Estimated model costs came to $0.011947 on Terra and $0.023545 on Sol. The automatic router used Terra four times and Sol for debugging. This sample is too small to rank model quality or speed.
- Before adding skills, the two-model rates and follow-up pair went from 10,162 input tokens to 6,789 with deferred schemas and focused lookup instructions. Baseline answer checks originally missed equivalent time and date phrasing. The answers were reviewed and the checks expanded.
- With the YSWS skill enabled, the same two prompts on Terra went from 9,562 tokens with duplicate work to 6,365 after tuning. A repeat used 6,414. The final run confirmed the program record, sheet and grant calculation reached the model. The follow-up reused thread context without calling another tool. The richer evidence costs extra compared with the earlier Slack-only run. Cache hits vary, so token savings don't translate directly into billed savings.
- The first Taste run fetched the manual but asked for a URL. After changing the guide and strengthening the test, it read the redesign protocol and gave three concrete suggestions while stating its assumptions. This tests advice, not a rendered website.
- Estimated total for all paid runs was $0.114671 using the local usage ledger. This is separate from the deployed ledger and is not an invoice.
- A local headless replay under a 256 MiB systemd limit ran 60 turns and 89 mock model calls. Three runs per configuration peaked at 211–212 MiB RSS with JIT and 146–148 MiB with JIT disabled. The skills build peaked at 147 MiB with JIT disabled. The test excluded the HTTP listener and live traffic. Production latency and memory remain unmeasured for this build.

## Feature gaps before the 0.4 update

The [11 runtime skills](https://github.com/techwithanirudh/gorkie/tree/e48e66fcece847957f0247f38222663dec6dff16/workspace/skills) and all their reference files are bundled verbatim with the upstream license. Gorkie’s development guides are separate. Breezy matches plain language, loads short native instructions and can search the full manuals in 2,800-character pages. The manuals cannot authorize operations. Owner overrides take priority.

| Skill | Available in this build | Remaining gap or dependency |
| --- | --- | --- |
| ysws | 70 dated program records, event and shop feeds, Slack search, Crossroads price sheet, regional rates and exclusions, grant math | Gorkie’s independent research agent checks individual claims. Breezy checks calculations. Other shops still lack the same normalization, continuous sync and cross-shop ranking. |
| taste-skill | Design guidance, manual search and code suggestions | Visual QA depends on a working browser and artifact pipeline. |
| unslop | Prose editing with the original guide | No independent style evaluation on real conversations. |
| topic-summaries | Thread and channel tools, memory and scheduled summaries | Less coverage for long channels with many active threads. |
| github | Repo reads, code search, checks, proposed writes and account connections | Credentials and signed approval govern writes. No isolated general-purpose workspace per member. |
| agentmail | Owner inbox and confirmed mail actions | Requires a configured owner inbox and an owner DM. |
| mermaid-diagrams | Source generation and syntax references | No dedicated rendering and validation pipeline. |
| agent-browser | Browser workflow and owner sandbox commands | No dedicated browser session and screenshot return tool tested here. |
| voice | Slack transcripts and a voice workflow | No managed speech synthesis or transcription runtime tested here. |
| wrangler | Configuration, deployment guidance and owner sandbox commands | No dedicated preview deployment and claim flow. |
| 67ify | Conversion instructions | No automatic third-party image upload or GIF delivery. |

The largest orchestration gap is specialist delegation. Breezy has one primary agent, a research helper, thread memory and background jobs. Gorkie also separates exploration, thread work, summarization and verification, with more detailed progress and handoff. Prioritize independent verification for disputed claims, then browser and artifact handling. Keep individual projects isolated on the single configured VM. Breezy only schedules a pause for a run it started or resumed and can identify, after 15 idle minutes. New work renews the timer. Provider limits remain independent.

## 0.4 update

The five areas above now have dedicated implementations. The final two-question synthetic OpenAI replay used Terra with a separate read-only checker. It validated the program data, spreadsheet and grant arithmetic. The follow-up reused evidence without a new tool call. The estimated $0.02852 for this pair includes asynchronous memory processing. Earlier diagnostic runs stopped when the harness counted requests before the memory observer settled, or reached its conservative per-run ceiling. Some incomplete runs have no final cost figure. The current harness waits for observer usage and releases request reservations as complete usage arrives.

- Delegation supports research, repository exploration, thread summaries and verification. The verifier is required after a program lookup when the turn has steps remaining. It returns uncertainty if the independent check fails. Read-only background jobs now run in the originating thread, with streamed task updates, elapsed times in Work, scoped inspection and cancellation.
- Public data checks returned 77 Phantom products, 32 Taiyaki items, 44 TTY prizes, 32 Torque samples, 61 Forge items, 37 Crossroads prices and 55 events. Those are observed counts, not permanent expectations. The separate India-region Embassy tracker is public. Breezy is not a member, so its automatic sync is unavailable. Direct queries can use a Slack event token for a limited public search of tracker bot messages. The fallback was tested with fixtures and does not cache messages or access the owner’s private search token. Login-only catalogs stay out of scope.
- The existing Instabox VM runs fixed browser and media actions as a separate unprivileged account. A Nest probe returned a JPEG of Example Domain, synthesized English speech, transcribed the sentence correctly, converted audio to MP3 and produced a GIF from a generated test clip. Media bytes stay out of model tool results. The smoke test did not post files or messages to Slack.
- A fresh browser can read and follow exact links on a user-provided public page and attach a viewport screenshot. It does not provide persistent logged-in sessions. Media is limited to short clips. This is a single shared VM, with one job at a time.
- The 49 offline tests cover scope, permissions, disabled writes, opt-out, repeated delivery, cancellation, feed fallbacks, rate calculations and VM lease renewal. They do not prove full equivalence with Gorkie.

## Reproducing the checks

`bun run typecheck`, `bun test` and `bun run build` run locally. `bun --smol dist/breezy.js --check-runtime` checks the guides, catalog and native memory store. The deploy script includes the manuals beside the bundle.

The following commands spend API credits. Use an isolated environment with only a trial OpenAI key and the listed settings. The cap is in microdollars per invocation. The trial allows only Responses requests to the two selected models and rejects hosted tools. Slack and price-sheet responses are fixtures. Separately, a read-only fetch of the public Crossroads planning directory and latest CSV parsed 37 items.

```sh
bun --no-env-file scripts/build.ts scripts/live-trial.ts dist/trial.js
TRIAL_MICROS=200000 BUN_JSC_useJIT=false bun --no-env-file --smol dist/trial.js --auto rates follow recall context debug taste
```

For both models, omit `--auto`. The final harness requires evidence of program, sheet and arithmetic results on the automatic rates case and a retrieved manual plus three suggestions on the Taste case. Model outputs vary. Review the answers as well as the automated checks.
