# Breezy

A Slack assistant for one workspace. One Rust process handles signed HTTP events, runs scheduled prompts and keeps short-lived conversation history in SQLite. Code runs on one existing Instabox Linux Medium VM. Only the configured owner can ask Breezy to change a repository, and only from a DM.

## Agent runtime

Rig 0.48 drives tool conversations and encodes OpenAI Decisions requests. Breezy checks the signed requester and available tools for each turn. The same transport reserves the estimated cost of every model call before sending it. Plain answers, streaming, web search and images keep their direct paths. The Rig CLI and extra network clients are disabled.

Try “Find recent threads about demo day” in a channel. Breezy can open replies from the threads it just listed while respecting participant consent. In a DM, try “Work in the background on explaining how themes load in https://github.com/example/project” with a real public repository URL. Breezy reads the supplied code and cites the revision. Only the original request can select the repository for this job.

## Learning and feedback

- “That was wrong, launch is on Friday” gives feedback on your recent answer and records a correction in the active channel thread. Short corrections and decisions use local rules. Thread notes remain untrusted context. Learning and thread observation can be paused in Home.
- “Always use raw links” and “always skip thread replies” change your own defaults across channels and DMs. These are fixed choices. Free-form personal notes stay in DMs. Ask for replies explicitly to override a default. DM “forget memory links” or “forget memory threads” to remove the setting.
- “Compact this thread” or `!compact` lets Breezy extract relevant sentences from older assistant turns for your routine follow-ups for a week. The most recent exchange, code blocks, deep requests and stored conversation are unchanged. Say “restore full context” to undo.
- “Feature request: …” and “bug report: …” go to the owner dashboard. Reports from channels and other members contain only a category, count and time. Short descriptions from the owner’s own DM can appear there. Reports expire after 30 days and the owner can resolve them. They never execute code. DM “show learning status” to check learning. The owner also sees aggregate counts and trial state.

## Thread notes, files and lookups

Say “list canvases” in a channel, then “read canvas FILE_ID”. Only canvases Slack reports as shared in that conversation are visible. Long canvases include a continuation command. Ask “list shared files” or “find files matching launch” for names and IDs from the latest 50 files. The agent can find canvases by title and open one from its results. It checks sharing again before reading. “Find sections in canvas F12345 launch” searches within a canvas and “list headings in canvas F12345” returns heading IDs.

- In an active thread, short statements such as “we decided to use Rust”, “blocked by shipping” and “the next step is testing” become thread notes locally. Breezy usually recalls up to three relevant notes or six for broader follow-ups. They expire after 30 days. Say “show thread notes”, “correct thread note ID new text” or “forget thread note ID”. Only the author can edit or remove an individual note. Leaving a thread clears its notes. Opting out removes your notes across threads.
- Open Breezy’s Home tab to require a mention for follow-ups, disable thread notes or pause learning. Disabling thread notes removes your existing notes. These controls don’t delete original Slack messages.
- Attach up to three of your own files to a DM or direct mention. The last speaker can also attach a screenshot with a follow-up question in an active thread. UTF-8 text can be up to 32 KB per file. PNG, JPEG and WebP images are limited to 1.5 MB each. OpenAI receives the attachments and question. Only the reply excerpt enters conversational history.
- Ask “Which YSWS programs are open?” or “How much is a keyboard in the Phantom shop?” The agent can read ongoing and upcoming events and the public Phantom, TTY, Taiyaki and Torque catalogs. Catalogs refresh after ten minutes. Torque exposes a sample. “Find an emoji for happy” checks the workspace emoji directory first. Breezy caches names for one hour. If a direct search finds nothing, the term goes to emojis.raygen.dev for suggestions. Model tool calls only search the local directory.
- “React with :wave:” adds a reaction to the current message. Add “on the original message” or paste a message link from this conversation after the emoji. “Remove reaction :wave:” removes Breezy’s reaction from the thread root. “Show reactions” lists counts on the root.
- Ask “what time is it for @member?” or “what are @member’s pronouns?” for visible profile fields. A Slack status lookup reads the current profile. These requests skip the model and leave email out of the directory cache.
- Deep tasks can ask for one independent second opinion while spend is on pace. The specialist receives a focused question with any supplied evidence. It has no other tools, history or credentials. The same budget checks apply.

## Personal GitHub connections

In a DM, try “list issues in owner/repo”, “show PR owner/repo 12”, “read file from owner/repo src/lib.rs” or “compare commits in owner/repo main feature”. Unconnected users can read public data subject to GitHub’s anonymous API limits. The owner’s existing integration stays limited to the configured repositories. A connected account takes precedence.

For private repositories, create a [GitHub App](https://github.com/settings/apps/new) and [enable device flow](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/generating-a-user-access-token-for-a-github-app). Set the homepage to `https://breezy.fazin.hackclub.app`, disable webhooks, and keep user token expiration enabled. Grant read access to Contents and Checks. Grant Issues and Pull requests read/write for reviewed changes. Install only on selected repositories. To support other members installing it on their own repos, allow installation on any account.

Set `GITHUB_APP_SLUG` to the last component of the app’s public URL, `GITHUB_APP_CLIENT_ID` to its client ID and `GITHUB_APP_CLIENT_SECRET` to a generated client secret. Keep the host’s separate base64-encoded 32-byte `CREDENTIALS_KEY` stable across updates. On a new host generate it with `openssl rand -base64 32`. Losing it requires reconnecting all accounts. Use Breezy’s Slack Home tab after opting in to connect or disconnect. Disconnect removes the local account and pending changes. Revoke the grant in GitHub settings to invalidate it at GitHub.

- Reads and confirmations use local routing with no model calls. Personal operations stay in DMs and never pass the token to the sandbox. Every write requires a one-use confirmation from the same Slack account in the original DM within ten minutes.
- Use `github repositories TERM` to search. For repository operations use `github OP owner/repo ARGS`. Lists support an optional page number. Read operations include `info`, `issues`, `prs`, `branches`, `commits`, `labels`, `issue`, `pr`, `comments`, `files`, `reviews`, `commit`, `checks`, `ci`, `tree`, `file`, `compare`, `code` and `search`.
- Try “create issue in owner/repo Title | Details”, “comment on PR owner/repo 12 Text” or “create draft PR in owner/repo feature main Title | Details”. Other operations include `close`, `reopen`, `edit` and `edit-pr` (number, title or body, then replacement text), `label`, `unlabel`, `assign`, `unassign` and `reviewers` (number, then names). The draft uses an existing branch.

## Sending a DM through Breezy

In a DM to Breezy, type “dm @member the build is ready” using a Slack mention. Review the destination, sender and exact text. Choose **Send DM** or **Discard** within ten minutes. Only the original requester in that DM can confirm once. The recipient sees the requester’s Slack display name, account ID and “via Breezy”. The sender cannot choose another identity. This flow uses no language model and keeps the draft in temporary storage.

Breezy checks both profiles again at confirmation. It skips deactivated users, bots, external accounts and opted-out members. The limit per UTC day is three deliveries per pair and twelve per sender or recipient. A failed Slack send can consume a slot. Recipients can DM “stop relay DMs” and “allow relay DMs” without starting an AI conversation. Messages arrive in the recipient's conversation with Breezy. Replies are not forwarded.

## Reading channel messages

Tag up to three channels in a question, for example “Breezy, what changed in #project?”. Breezy checks up to three pages of 50 posts per channel and opens up to six relevant threads across the request. A same-workspace message link selects its thread directly. The model receives up to 30 eligible posts and replies in chronological order with short source numbers. The server expands these into links. It skips bots, opted-out authors, people without consent and external channels. Ask for raw URLs to get copyable source links. “What about the replies?” continues the last lookup by the same person in the same thread for up to 30 minutes. Temporary storage keeps the channel IDs, selected thread timestamps and whether the question was about direct mentions. Permissions are checked again on each lookup.

“Who pinged me?” checks up to 50 recent top-level channel posts for direct tags of the requester. It counts eligible human posts and app mentions locally, including Block Kit mentions, without sending those posts to a model. It distinguishes an app showing your exact display name in backticks from an actual Slack tag. A correction like “nah in #project” repeats the check there. Slack notification delivery and unread status are outside this check.

For tagged private channels Breezy checks [Slack membership](https://docs.slack.dev/reference/methods/conversations.members/) for the signed requester before reading and again before replying. Use the original channel or a DM. Missing access, an incomplete membership check or another destination prevents delivery. This lookup does not save the answer to chat history or the shared response cache.

## Optional owner integrations

Set `AGENTMAIL_API_KEY` and `AGENTMAIL_INBOX` for a dedicated mailbox. In an owner DM, use “show my inbox”, “list email threads”, “read email ID” or “read email thread ID”. Draft with `!email address | subject | message` or `!reply_email message_id | message`. Use “get email attachment MESSAGE_ID ATTACHMENT_ID” for a temporary private download link. Send one of your own Slack-hosted images or text files with `!email_file FILE_ID address | subject | message`. Confirmation rechecks the file against the preview.

To prepare a Hack Club emoji, DM Breezy as the owner with one PNG, JPEG or WebP and “make this an emoji called breeze, wind”. The first name is primary and the rest are aliases. Breezy processes your own Slack attachment locally (up to 1.5 MB and 2048 × 2048) and returns a private, square 128 px PNG. No emoji token is needed.

Post the PNG with the supplied caption in [#emojibot](https://hackclub.slack.com/archives/C02T3CU03T3) and choose “as is” in the thread. When Breezy is a member, it offers to post the image publicly for you. Submission still needs a one-use confirmation within ten minutes and Emojibot handles installation. You can also use `!emoji upload NAME FILE_ID`. For an existing emoji, `!emoji alias NAME ORIGINAL` and `!emoji remove NAME` direct you to Slack’s settings. Sending mail also requires one-use confirmation in the owner DM. The model cannot send either on its own.

## Owner dashboard

Open [Breezy on Nest](https://breezy.fazin.hackclub.app/admin). Run `/breezy admin` in Slack as the configured owner and enter the private code within two minutes. Requesting a new code invalidates the previous one. The site uses a one-hour, secure, HTTP-only session cookie. Sign out when finished. Codes and sessions expire on restart. For another host, change `ORIGIN` in `src/admin.rs`, the Home link and the Slack request URLs before deploying.

- **Overview** shows estimated monthly spend, the remaining allowance, a projection, seven UTC days of text usage, current memory, cumulative main-thread CPU time, provider errors, VM use and recent controls. Select Total, Input, Output or Cached to compare the same seven days. Select a day for request counts, cached input share and average request time. The theme switch remembers your choice on this device. Select Refresh for current readings. Projections extrapolate the elapsed month, using at least one day.
- **Jobs** shows IDs, timestamps, member IDs and states. The owner can pause or cancel jobs and resume their own. Other members' prompts and results stay out of this view.
- **Automation** shows nine tracked Slack permissions and integration configuration. Use the settings menu to jump to a section. This page manages schedules, member spending ceilings, opt-in policy and shared skill removal. Edit or clear the public owner profile here. Breezy uses the optional BREEZY_PUBLIC_PROFILE setting until the first edit. This profile can appear in public replies. Use owner DMs for new skills and approvals.
- **Activity** shows estimated costs by model and feature since tracking began, diagnostics, routing, feedback, aggregate preference saves, tool reads, reused answers, locally planned jobs and the last 50 control events with an action filter. Omitted context is counted in bytes, not provider tokens. Model and feature totals describe the same requests from two perspectives. Failed calls can leave outstanding reservations outside both breakdowns.
- **Pause bot** suspends processing and clears approvals. Resume the service first, then resume interrupted jobs separately.

## Everyday requests

- Ask Breezy to read a public GitHub project. Paste the link with your question or as a follow-up when it asks for the repo. In an active thread, the same requester can send just the link. Breezy checks eligible replies for a missed link. For the owner, it can also look for a matching repo name in public Hack Club Slack and ask which one if several match.
- As owner, ask “How does this project load themes?” with a public GitHub link in a Slack thread or DM. Breezy uses the existing Linux Medium VM to clone the default branch at depth one. It reuses the Git objects, checks for updates on a new request and keeps follow-ups on the same commit for ten minutes in that thread. No GitHub credentials or shell access are granted by a link.
- The VM searches a bare clone without checking out or executing repository code. It receives the public repository name, revision and selected search terms. It keeps up to three clones under `~/.cache/breezy-public-v1`. The bot can read surrounding lines at that commit directly from public GitHub, search again by name or phrase, and request additional pages. Only selected paths and filtered evidence go to OpenAI. Replies can include the original source and line numbers.
- Searches report tracked entries and text files searched separately. The reader skips links, binary files, hidden and sensitive paths, unsupported path characters and files over 2 MB. It stops after 160 MiB of candidate content. Large trees, low disk, VM cooldown or a busy machine can trigger the public GitHub API fallback. That fallback selects up to 80 paths and reads files of up to 96 KB. Other members always use the public API reader.
- “What’s Loadout?” and “Where are the Loadout shipping docs?” use public channel descriptions and the [public docs index](https://hackclub.slack.com/archives/C0C92STM56C). The [December draft](https://hackclub.slack.com/archives/C0B9KCZU13N/p1797418959164009) describes the four tracks. Treat rewards and eligibility as provisional.
- “What’s new in Loadout?” checks the bulletin live. The same phrasing supports Embassy, TTY, Hideout, Tandem, Hack Club AI, YSWS, Cryne and zrl-land. Breezy verifies channel visibility before showing excerpts. “Find in this channel shipping” returns links in the originating channel, including private channels where Breezy is a member. It never adds private channel posts to the public guide.
- “Who is Jerry in Slack?” asks for a directory match. Reply with the actual tag, even followed by “this guy”. The signed Slack sender alone determines access. The [manifest](slack-manifest.json) requests `users:read` for [profile names](https://docs.slack.dev/reference/methods/users.info/) and `search:read.users` for [name search](https://docs.slack.dev/reference/methods/assistant.search.context/). Reinstall to grant these scopes. Without them the tagged ID still opens the right Slack profile. Name search needs Slack’s event token. The signed owner can ask “show public activity by @member” or “bg check on @member” in a channel or DM. Breezy privately summarizes public project work with up to three inline sources. Only posts by the tagged account qualify. It keeps the selected account, question and a short summary in memory for ten minutes for that owner in that thread. Follow up with “what did they ship?” or “did they review any submissions?”
- “Work on project Tandem” sets a one-day focus in your DMs. Try “decision: use Rust”, “bug: missing timestamps”, “next: test exports”, “correction: use UTC” or “for Tandem, we decided to ship Monday”. Each new note replaces the previous note of that kind. Learned notes expire after 30 days and share the 24-note allowance. “Show project Tandem”, “end project focus”, “forget project Tandem” and “pause learning” are local.
- “Wait, actually use Rust instead” redirects a text task or one active DM job in the same thread. “Redirect job ID new requirements” discards old steps and restarts an eligible job up to twice. Already submitted calls can still cost money. Use **View plan** to check completed, current and remaining steps. Jobs narrow each specialist’s input to the task and step. Simple jobs skip paid planning and a separate verification turn.
- “Project deadline in 2d send the demo” creates a DM reminder. In the owner DM, “watch issue owner/repo 12” and “watch deployment owner/repo production” opt into seven days of change notifications. Five watches share a five-minute polling interval. Use “stop watching ID” to remove one. GitHub must allow Issues or Deployments read access on that repository.
- A code block can offer **Save code as file** for 15 minutes. The button is tied to the original requester and thread.

### Runtime and improvement

Ask “what’s your repo?” to see the public repository and deployed source fingerprint. The fingerprint covers the Rust and embedded UI modules in the running binary. It differs from a Git commit ID. The owner can DM Breezy these requests without spending model tokens.

- “Show your runtime” lists the build, budget, VM accounting, jobs and skills. “How much budget is left?” separates estimated headroom from spendable headroom after the safety reserve. These estimates cover requests billed through this installation.
- “Check Instabox” fetches the actual machine state, runtime limit and cooldown. “What tools can you use?” checks the current conversation, installed Slack permissions and feature settings.
- “Inspect your code” lists deployed modules. “Inspect your code budget.rs IMAGE_LIMIT” searches up to 12 matching source lines. “Read your repo” or “read your repo README.md” checks the allowlisted GitHub default branch separately. The model also has an owner-DM-only read tool for questions about its implementation. It cannot open runtime files.
- “Audit yourself” combines recorded feature spend, latency and feedback with a suggested place to investigate. Breezy can trial small, reversible changes to reply style and thread participation. Privilege changes, custom skill publication, code publication and budget changes require the owner. The bot never deploys its own changes.

### Owner controls

**Jobs** shows a short-lived timeline of tool names and states. It refreshes every five seconds while visible. **Check state** reads the existing Instabox machine without waking it. Manual wake consumes free-tier runtime until suspension. **Automation** lets the owner edit their own notes, set per-feature access and monthly limits, publish or withdraw suggested skills, and apply or roll back pending strategy changes. Two successful ratings for a supported workflow can suggest a predefined skill without copying the underlying messages. **Activity** estimates avoided tokens using original response usage on matching cache hits. Local replies are counted separately.

## Try it

DM Breezy, mention it, or start a request with “Breezy, …” in a channel it has joined. In active threads, clear follow-ups can continue without another mention. Try “Draw a fox in a spacesuit”, “What’s the weather in Dubai?” or “What decisions were made in this thread?” Breezy picks a public skill from the request. Commands remain available as shortcuts. Execution, moderation and changes to shared settings still require explicit owner actions.

Breezy answers in English. Channel participants share the recent conversation in that thread. Try “keep going”, “give me an example” or “make it shorter”. For seven days after an answer, the same person can keep talking in that thread without a mention or a special phrase. Breezy checks ambiguous replies when another speaker joins, and skips acknowledgments and messages directed to other people. Say “leave this thread” to end participation. The consent check still comes first. Say “that helped” or “that was wrong” to rate your most recent answer in this thread without a rating bar.

Generated replies, streamed drafts and completed jobs use [Slack Markdown blocks](https://docs.slack.dev/reference/block-kit/blocks/markdown-block/) for emphasis, headings, links, lists, tables and fenced code. Generated Slack mention directives are escaped. A confirmed block-format rejection falls back to plain text while keeping controls. Network failures do not trigger a second post.

Breezy sends tool progress as [Slack stream tasks](https://docs.slack.dev/reference/methods/chat.startStream/) and falls back to editing a single reply if unavailable. Say “stop” or `!stop` in the thread to interrupt your turn. For Slack’s native Stop control, save the [app manifest](slack-manifest.json) with the [agent_session_stopped event](https://docs.slack.dev/reference/events/agent_session_stopped/). A stop cannot undo actions already submitted. A VM job reports startup or resume, execution and confirmed pause. A VM already running stays running. For deep chat, Breezy requests an optional [public reasoning summary](https://developers.openai.com/api/docs/guides/reasoning/) and can show a short excerpt labeled Approach. The provider may omit the summary. It stays out of stored conversation context. No raw reasoning or encrypted reasoning items are sent to Slack.

The first time someone DMs Breezy, mentions it, or addresses it by name in a joined channel, a private prompt asks for workspace-wide consent. **Agree and continue** answers the original request and remembers the choice across channels, DMs, restarts and thread changes. Old seven-day thread approvals do not grant this broader permission. **No thanks** stops invitations. DM “opt in” to reconsider or “opt out” to revoke access.

A pending question and its Slack event token stay in memory for up to ten minutes. A restart discards pending requests. A direct retry can bring back the prompt before it expires. Top-level requests get a private prompt in the channel, while thread replies get it in the open thread. Accepting one prompt resumes only that request and invalidates the others. Ordinary bystander questions do not trigger invitations. After consent, unmentioned follow-ups still go through participation checks. Leaving a thread stops replies there without resetting anyone’s workspace consent. “Forget this thread” clears personal context there.

Open **Breezy → Home** in Slack to choose a response style. The owner also sees estimated spend, image attempts and cost, first-use invitations and decisions, token usage, average API latency, routing counts, skipped replies, errors, denied commands, pending approvals, schedules and feedback. Select **Refresh** for a new snapshot.

| Request | Result |
| --- | --- |
| `/breezy` or `!help` | Commands for your role. The App Home tab also shows these. |
| `!search what changed in Rust this week?` | Web search with source links from OpenAI. |
| “Find in this thread deadline”, “show links in this thread”, “show questions in this thread” | Up to eight source-linked results from one page of up to 100 messages. Questions are identified by punctuation. |
| “Bookmark this thread”, then “what’s new since my bookmark?” | Save your place for 30 days and get excerpts of subsequent replies. Bookmark again to move the marker. Replies are visible in the thread. |
| DM “wait 10 minutes then check the launch plan” | Run a read-only question once in this DM thread after 1 minute to 6 days. Pending jobs survive restarts and count against normal job limits. Say “stop” for a single active job or “cancel job ID”. Forgetting the thread removes its delayed jobs. |
| DM “remind me in 20 minutes to check CI” | Personal one-time reminder in the same DM. “Show my reminders” lists IDs and “cancel reminder ID” removes one. |
| `!summary` in a thread | Decisions, open questions and next steps from up to 40 messages, with buttons for up to ten cited sources. Pending, muted and rejected participants are skipped. |
| `!plan`, `!debug`, `!write`, `!explain`, `!decide` | Follow the command with a task to pick an answer format. |
| `!deep` | Ask for a more detailed reasoning pass. |
| `!whoami` or `!verify @member` | Check the signed sender or selected Slack ID against the configured owner. Display names and quoted messages confer no privileges. |
| `!leave` or “Breezy, please leave this thread” | Stop following the thread for everyone. Mention Breezy with a new question or use `@Breezy !join` to resume. |
| `!forget` | Clear your thread history, cached recap, saved record, bookmark and learned style, and mute implicit replies to you here until you address Breezy again or the mute expires. |
| “Draw a paper sailboat in a storm” | Generate one 1024×1024 PNG in this thread. Everyone shares 20 attempts per UTC calendar month. |
| `!every 6h !search latest Rust release notes` | Owner only. Run a prompt in this thread at an interval of at least 15 minutes. |
| `!tasks`, `!pause ID`, `!resume ID`, `!delete ID` | Owner only. Manage this conversation's tasks. |

Breezy still welcomes new members of `CHANNEL_ID`, replies to `:ultrafastparrot:` and reacts to “super sus” with `:susge:`. The custom emoji must exist in your workspace.

### Natural requests and controls

- Say “cancel” in the same conversation to cancel your own request. Longer standard and deep responses stream into a single Slack message. Cancellation stops local work where possible. A provider request that already started can still cost money and retains its budget reservation.
- Say “remember this thread” to keep a cited decision record for up to 30 days from a sample of up to 100 messages. Say “show saved summary”, “correct the record …” or “delete saved summary”. Each participant controls their own saved copy. Replies in the channel remain visible to the thread. Deleting the record leaves previously posted Slack messages in place.
- DM “opt out” to disable responses to you or “opt in” to enable them again. Member Home shows personal cost estimates. Owner Home adds recent controls, VM usage, summary citation coverage, watched drafts, call costs and latency percentiles.
- Owner schedules support “schedule daily Asia/Dubai 09:00 prompt”, “schedule every 6h prompt” and `!cron Asia/Dubai 0 9 * * 1-5 | prompt`. Use IANA time zones and five-field cron patterns. Schedules are limited to one run per 15 minutes. Use `!runs ID` for the last ten outcomes. Set `!quiet Asia/Dubai 22-07` or `!quiet off` in an owner DM. Quiet runs are skipped. Failures delay retries, alert the owner on the first and fourth failures and pause after four.

## Owner DMs

| Command | What happens |
| --- | --- |
| `!slack launch date` | Find up to six public messages with direct source links. |
| `!brief launch date` | Summarize matching excerpts with numbered citations. |
| `!background @member [topic]` | Summarize public project posts by that exact Slack account. No outside records, reputation ratings or guesses about a person. |
| `!usage` | Show monthly estimated spend and today's text request metrics. |
| `!improve [goal]` | Suggest a default answer style from aggregate feedback and the supplied goal. |
| `!teach reply example`, `!teach quiet example`, `!tune` | Calibrate when Breezy should respond in a thread. |
| `!apply ID`, `!rollback` | Accept a pending change within ten minutes or undo the last applied change. |
| `!status` | Show which integrations are configured, the task count and the vote count. |
| `!issue fazin-ahamed/breezebot 12` | Read an issue. |
| `!review fazin-ahamed/breezebot 12` | Review up to 20 PR files and 32,000 characters of diff. Feedback stays in the DM. |
| `!fix fazin-ahamed/breezebot README.md Clarify how to start locally` | Preview one exact replacement per file on the remote default branch. Supply up to three comma-separated paths totaling 32 KB. |
| `!run node --version` | Run a command on the configured VM with an 80-second process timeout. Show exit status and the last 2,200 characters. |
| `!ban @member 1h spam`, `!bans`, `!unban @member` | Moderate access. Durations support m, h, d, w and perm. |
| “Explore repo fazin-ahamed/breezebot” | List up to 100 files. Add a path for a bounded text preview. |
| “Watch draft fazin-ahamed/breezebot 12” | Check draft PR check runs every three minutes for up to a day. Use “stop watching draft fazin-ahamed/breezebot 12” to cancel. Requires GitHub Checks read access. |
| “Search Slack for #project launch” | Select a channel mention to filter to a joined public channel. “Compare Slack sources about launch” compares cited messages. |
| “Draft a post to #project text” | Review a plain-text cross-channel post. The bot rechecks public channel membership before sending. |
| “Replace in canvas F12345 existing phrase &#124; new section”, “Insert after in canvas F12345 existing phrase &#124; more content” | Preview replacing an entire matching section or inserting after it in a Breezy-created canvas. Slack must return one match. Confirmation rechecks the channel, section ID and update timestamp. |
| “Create a canvas in #project Title &#124; text”, “Append to canvas F12345 text” | Preview a channel canvas or append to a Breezy-created canvas. |
| Attach a text file with an instruction | Analyze your own Slack-hosted UTF-8 file up to 32 KB. File text goes to OpenAI. The explicit form is `!file F12345 question`. |
| `!limit @member 200` | Set a recurring monthly spending ceiling in cents. Zero disables paid calls. The workspace limit still applies. |
| `!mod @member`, `!unmod @member` | Grant or revoke time-limited moderation. Moderators can ban ordinary members for up to 24 hours and lift their own bans in DMs. They receive no owner tools. |
| `!optin on`, `!optin off` | Limit eligible member lookups to opted-in members or restore general access. First-use consent for conversations is always required. |
| `!audit`, `!stopall`, `!startall` | Inspect recent control events, suspend requests and schedules, or resume. A stop clears pending approvals and requests cancellation. Submitted external operations may finish. |
| `!jobs`, `!kill ID` | Inspect or stop the current VM job. Commands run in a per-thread working directory on the shared VM. |

### Working with Breezy

| Example | Behavior |
| --- | --- |
| “Remember that I prefer Rust examples” | Personal DM memory. “Show my memories”, “forget memory ID” and “clear my memories” manage up to 24 entries lasting 90 days. Matching terms and stated preferences select at most three entries for ordinary DM replies. Clearing entries leaves past conversations intact. |
| “I'll ship the fix in 2 hours” | In a DM, offers a reminder. A signed click from the author starts the timer. |
| “Work in the background on a migration plan” | DM job with up to two subtasks, a final verification pass and progress controls. “Research in the background …” uses public web search for the subtasks. |
| “Show my jobs” | Follow with “show job ID”, “pause job ID”, “cancel job ID” or “resume job ID”. Incomplete steps may incur new charges on resume. |
| “Export PDF last answer”, “export report …” | Local ASCII PDF or UTF-8 Markdown export. The last answer is the compact version kept in thread history, up to 750 characters. |
| “Export spreadsheet Name,Score;Ada,9” | Local CSV from simple comma, tab or pipe-separated cells. Semicolons or newlines separate rows. Formula-like cells are escaped. |
| “Make a chart of Mon 10, Tue 14, Wed 9” | Local SVG bar chart from up to 20 nonnegative values. |
| “List skills”, “use skill review my draft” | Load one approved prompt template. Skill output cannot invoke a privileged command. |
| Owner DM “propose skill review List risks and one check per risk” | Review the exact template, then approve with the supplied name and token within ten minutes. “Save this workflow as NAME” proposes the previous compact request in the same thread. Anyone can use the published template. Keep private information out. |
| Owner DM “catch me up on #ship over the weekend” | Up to 24 eligible posts from one page of 100 top-level posts in a joined public channel. Select a channel mention. Supports today, yesterday, a duration such as 2d, or a rolling seven days by default. Calendar windows use UTC. |
| Owner DM “every Friday at 15:30, summarize channel #ship” | Weekly schedule in Asia/Dubai, default 09:00. Explicit cron and daily tasks can use any installed IANA time zone. A scheduled “use skill NAME …” loads the current approved version at run time. |
| Owner DM “browse https://example.com headings” | Launch an isolated Chromium profile inside the pinned VM. Extract text, headings, links or tables. Use “find PHRASE” to read matching snippets or “follow LINK LABEL” to open one unambiguous same-origin link. The proxy restricts requests to the chosen HTTPS host and pinned public IPv4 address. No sign-in or form submission. |
| Owner DM with an attached screenshot and question | Analyze an owner's Slack-hosted PNG, JPEG or WebP up to 1.5 MB using low-detail vision. The image goes to OpenAI. |
| Owner DM “investigate issue owner/repo 12 src/main.rs” | Review the issue against up to three selected file excerpts. “Fix issue owner/repo 12 path” generates a separate approval preview. |
| Owner DM “review your mistakes” | Show aggregate signals. “Test improvement owner/repo path goal” incorporates diagnostics into a proposed patch and requires a VM comparison before approval. |

One worker runs background jobs sequentially. An explicit two-item list or a research request specifying a single search skips the planning call. The final check receives numbered findings without the redundant source appendix. Breezy restores the links locally. Queued jobs survive restart. Interrupted jobs wait for explicit resume and continue from the last saved step. Work data expires after seven days. Each member other than the owner can start two jobs per UTC day under the shared AI and personal spending limits. At most three unfinished jobs per person and 200 total retained jobs are allowed. Opting out clears that member’s jobs, memory entries and reminders.

### Approval and repository checks

Slack publication and ordinary PR previews require a single-use owner click within ten minutes. Eligible self-fixes follow the automatic checks described below. Breezy never merges. A failed GitHub write can leave a branch behind.

For a public repository, **Run checks again** consumes the preview and requests a new one. Multi-file proposals require a check before approval. Breezy clones the pinned base into a temporary directory and creates a separate Git worktree for the proposal. The checks run sequentially with up to 32 seconds each. A failing proposal blocks the PR. On approval Breezy verifies the base revision, rebuilds the proposed Git tree through GitHub and compares the checked tree ID before creating a branch.

Set `BREEZY_TEST_COMMAND` to run the project's tests for every preview. Without it, single-file `!fix` previews outside the automatic scope initially skip tests. Issue fixes and harness improvements require comparison. VM comparisons check whitespace and parse supported Python, JSON, JavaScript, Bash and Rust files. An absent required parser blocks approval. Other files receive only a whitespace check. Syntax checks do not verify behavior. Private repositories support unchecked single-file previews only. Tests and VM jobs share one machine. Only use trusted repositories and commands. Keep credentials off the VM, including its shared volume.

On a failed proposal check, Breezy can make one further edit attempt using the same source revision, failed edits and a short failure category. It skips retries under budget pressure or on a timeout. No raw test log is sent back to the model. All GitHub writes still require approval.

### Personal memory

Open Breezy → Home → Your memory. Select View notes to inspect your DM notes and Forget to remove one. Pause learning stops new automatic preferences and clears pending signals and learned style. Saved notes are still usable until deleted. No other member can view them in Home or the owner dashboard.

- In a DM try “I prefer Rust examples”, “I prefer short answers” or “actually, I prefer Python examples”. A recognized preference replaces the previous value in its category for 90 days. Repeated edits like “make it shorter” teach one preference for 30 days after two matching requests within seven days. Explicit preferences take priority. Automatic style preferences use predefined values for length, layout, worked examples and programming language.
- Use “remember that …” for a freeform note. Ask “show my memories”, “update memory ID new text”, “forget memory ID”, “clear my memories”, “pause learning” or “resume learning”. Breezy retrieves up to three notes per relevant DM. Clearing notes leaves existing conversations intact. Say “forget this thread” separately to clear your local thread context.
- Preference matching runs locally without a model call. It never changes permissions, performs training on a model, rewrites code or deploys a change.

### Finding earlier work

- In a thread, try “search thread notes for deployment”. Full-text search can reach older notes outside the recent context window. Each result links back to its original Slack message. Corrections and deletions update the index immediately.
- In a DM, try “search my memories for deployment” or “show my project index”. Say “work on project NAME” to focus for a day. During focus, relevant observations from your own DM threads about that project can carry across those threads. “End project focus” stops automatic cross-thread recall. “Show project NAME” reads the notes directly. “Forget project NAME” removes the project's saved notes and DM observations. Channel notes stay in their original thread.
- SQLite builds a temporary, contentless FTS5 index from saved notes at startup. Stemming and ranked keyword matches run locally. If those miss, a memory search or contextual follow-up can compare the question with eligible notes using [OpenAI embeddings](https://developers.openai.com/api/docs/guides/embeddings/). Each request batches at most 24 uncached notes and returns up to two matches. The temporary cache holds at most 512 vectors of 256 bytes each. Replacing or deleting a note removes its vector. Results are checked against the current notes and permissions again before use. The index contains no general Slack archive.
- Semantic recall shares the observer's memory allowance. It skips suspected secrets, paused learning, disabled observations and periods of budget pressure. Local search keeps working when the provider is unavailable.
- After a single-image DM, “what failed in my previous screenshot?” can reuse a short excerpt of Breezy's previous answer. Breezy checks file access and ownership again. Up to eight excerpts stay in the same member's DM for seven days, limited to the matching project focus. The feature stores no pixels and makes no second vision call. For a fresh inspection, attach the image again. Pausing learning or clearing memories removes these excerpts.
- After an ordinary successful conversation, the observer can review short messages from one consenting speaker in the background. It considers at most eight new messages and eight previous observations. It uses a four-message threshold or a quiet period of at least 90 seconds, checked by the scheduler. A single short message under 72 bytes waits for more context. Unprocessed batches stay in memory for up to one hour and disappear on restart.
- GPT-6.1 Terra selects message positions and categories. The server takes the original text, sender and timestamp from Slack events. The model can mark an older automatic note superseded, but cannot edit human notes or issue tool calls. Superseded notes remain inspectable until expiry. Messages containing links, tags, code fences, multiple lines or suspected secrets are skipped. The observer does not ingest bot answers, tool outputs or files.
- The observer defaults to $1 per month within the shared $25 limit. It yields when the budget is under pressure. Adjust **Memory** under **Automation → Feature limits**. **Activity** shows reviews, new observations, recalls and searches. The **Memory** shortcut filters, adds, edits and removes the owner's personal DM notes. Thread observations are reviewed in Slack.

### Search access

In an active thread or DM the owner can ask “research about @member” or “what has @member shipped?”. Breezy resolves the signed tag, checks public project posts and links directly to the evidence. A reply from the same user can ask for more. The research appears only to the owner. Ordinary members can look up a tagged profile and public title. The fallback can read one thread per joined public channel when Slack lists the selected member among its repliers.

The existing install can search recent history in up to 12 joined, local public channels, sampling up to 100 top-level posts per channel. It reports how many channels responded. Plain keyword searches use no OpenAI tokens. For owner-requested member summaries, Breezy can send OpenAI a short question, the last summary and up to ten filtered public excerpts. The model can request one more search for up to five additional excerpts from that account. Briefs, comparisons and agent searches can send short excerpts to OpenAI. The model can read eligible messages in the thread, published skills and linked public repositories. It can search public Slack project posts for the signed owner in DMs and verified local channels. Replies to project questions are visible in the requesting conversation. Member activity stays private to the owner. Ordinary requests get up to two function reads. A request using an Instabox clone can use up to six, with the same spending checks on each model call. For example, ask “Which steps does the release skill require?” or “What did people say about the launch on Slack?” Raw tool responses and Slack action tokens stay out of conversation history. The final answer can remain in the originating conversation.

Apply the full [Slack manifest](slack-manifest.json) to the existing app and [reinstall once](https://docs.slack.dev/app-management/distribution/) to grant the added scopes. Code updates using those grants need no reinstall. The manifest includes permissions for file search, canvas reads, reaction and emoji lookups, user groups, opening DMs, group DM history and agent context events. A grant alone does not implement a tool.

Ask “what’s pinned here?” or “find the channel bookmarks” in a channel. Breezy checks the channel and membership, filters pins by author consent and returns up to eight matches from the first 100 entries. It skips bookmark URLs with credentials or query strings. The agent can discover readers in DMs and channels, reuse the previous requester’s topic for follow-ups and switch readers after a failed lookup. Discovery loads at most two readers. Its extra step does not raise the two-read limit.

#### Owner DM actions

- “Search my private channels for launch” and “search my DMs for launch” use [Slack Real-time Search](https://docs.slack.dev/apis/web-api/real-time-search-api/) for the owner's account. DM search includes group DMs. Slack limits results to conversations the account can access and requires consent for private search. Up to six excerpts and original links return to that DM. These requests never fall back to public history.
- “What’s @member’s email?” reads the tagged local member’s visible Slack email. Neither private search results nor email addresses enter the profile cache, chat memory or model input.
- “Post as me in #project shipping Friday” shows a ten-minute, single-use preview. Only the owner can confirm it in the original DM. The [custom sender](https://docs.slack.dev/reference/methods/chat.postMessage/) uses the owner's Slack display name followed by “via Breezy”. The target must be a joined local public channel. The model cannot choose a sender or approve a post.

Public searches use the event authorization and can fall back to joined public channels. For private searches, authorize the user scopes in Slack. If the workspace requires a separate user token, set `SLACK_OWNER_SEARCH_TOKEN` in the host environment to Breezy's **User OAuth Token** from the owner's installation under **OAuth & Permissions**. Keep `SLACK_BOT_TOKEN` unchanged. Breezy checks the user and workspace with Slack before each use of a configured user token. Without it, Breezy tries only the signed event's short-lived authorization.

### Teach Breezy when to reply

In an owner DM, try `!teach reply Use cargo test :: Can you show me the command for one test?` or `!teach quiet Use cargo test :: Anyone up for lunch?`. The optional text before ` :: ` is the earlier reply. Examples go to the decision model. SQLite keeps the label, score and a digest for 90 days. With at least three distinct examples per label, run `!tune` to evaluate a threshold. Changes outside the automatic trial rules require review. Check the training and held-out error counts before using `!apply ID`.

Personal learning scores the last 16 ratings from the past week for each person. It favors styles that earned helpful votes. Duplicate ratings on the same answer count once. The owner can request a proposal based on aggregate vote counts by style. Manual preferences last a year.

### Automatic improvements

Automatic trials are on by default. The owner can DM “show automatic improvements”, “pause automatic improvements”, “resume automatic improvements” or “undo your last improvement”. The same controls appear under **Automation** on the admin dashboard. Turning trials off immediately restores the original settings. Each trial uses local checks and makes no extra model calls.

- **Thread participation.** With at least 12 distinct owner examples of each label, Breezy can raise the reply threshold by up to three points. It must fix at least two errors in training and two on held-out examples without missing any previously correct requests. Three fresh examples where the new threshold correctly stays quiet confirm the change. One newly missed request in those examples reverses it. Consent rules stay in force.
- **Reply style.** At least six people and 90% of matched voters must rate a candidate at least 80% helpful and 20 percentage points above the default for comparable requests. Breezy tries it with about a quarter of eligible members on quick and standard replies. Personal styles and paused learning take precedence. Four helpful ratings among five distinct trial participants confirm the change for all eligible members. Two negative ratings in a group reverse it.

Only one style or participation trial can run at once. A trial expires after seven days without confirmation. Confirmed changes require fresh evidence every 30 days. Rollback pauses trials for seven days and disqualifies the old evidence. A trial never replaces the stored default or authorizes a new tool, permission, spending limit or deployment.

**Shared skills.** Breezy can share the exact built-in debugging, planning, explanation or rewriting workflow as a named shortcut for 30 days. The current template needs five distinct helpful voters and at least 90% positive feedback. Custom and captured prompts still require owner review. Two different members reporting a bad shortcut withdraw it. The owner can withdraw it under **Automation** or turn off automatic improvements to remove all automatic shortcuts and stop new automatic PRs.

**Code.** In an owner DM, try “improve your code in src/community.rs so the member lookup recognizes another phrasing”. With automatic improvements on, a small single edit within the deployed calculator, member research matcher, direct skill selector or Markdown formatter can open a ready PR automatically. The target must be Breezy’s public main branch. The default comparison checks formatting, the dashboard script, deployment script, Python scanner tests and the offline Rust suite. Instabox needs Rust, SQLite headers, Node, Python and a warm Cargo cache. It reuses dependencies and recompiles the bot for each checkout. Both passing and failing baselines qualify if the new suite passes every executed test, with the same total and ignored count. Ignored live integration tests are separate. A different configured test command disables automatic approval. The service rechecks the base and matches GitHub’s tree to the tested tree. No automatic merge or deployment occurs. Pause automatic improvements to disable this path.

A new owner-approved default style runs with a seven-day fallback. Four or more negative ratings from the first five distinct members using that default revert it. Manual and learned styles are excluded. This can only restore the previous style. The owner controls merging and deployment.

### One persistent sandbox

Create one Linux Medium VM using the agent-browser template (4 vCPUs, 8 GiB). Set `INSTABOX_MACHINE_ID` to its ID from `instabox ls --json`. Breezy checks the ID, template and size before use. There is no create, resize or delete path. Replacing the VM requires updating the ID and redeploying.

In the owner DM, “checkpoint workspace stable” saves the current thread directory and “restore workspace stable” restores a copy, keeping the prior files under the sibling snapshots directory. Up to three named saves of 100 MiB each are allowed per thread. These copies share the VM disk. Clean up old files with `!run` after reviewing them. Instabox supplies the actual runtime, cooldown and idle limits.

The daily VM execution budget is 1,800 seconds UTC. Each job reserves 90 seconds and releases unused time on a confirmed result. This excludes startup and idle time. Per-thread directories organize files and share the same OS user. Breezy starts a stopped VM or resumes a paused one, then requests a pause after the job, including failed jobs. A VM that was already running stays under its existing idle policy. Keep automatic idle pause enabled in case of connection loss. One job runs at a time per bot process, and a second request gets a busy reply. Breezy passes the Instabox key only to the host CLI. It never supplies Slack, GitHub or OpenAI credentials to the VM.

## Install

1. Use Linux with system IANA time zone data, SQLite 3.38+ with JSON support, the SQLite development package, pkg-config, Rust 1.97.1 or later, a C compiler and the [Instabox CLI](https://instabox.sh/docs). Copy `.env.example` to `.env` only for a fresh setup. Restrict it with `chmod 600 .env`. Fill in Slack's bot token, signing secret, workspace ID and sole owner member ID. The bot checks the workspace with `auth.test` on startup.
2. Configure an OpenAI key and optionally set `OPENAI_MODEL` (default `gpt-6.2-sol`). For GitHub, use a fine-grained token restricted to the comma-separated `GITHUB_REPOS`, with Contents and Pull requests read/write. Add an Instabox API key with machine read/write access. The integrations are independent.
3. Run `cargo test --locked` and `cargo run --release --locked`. Local defaults are `127.0.0.1:3000` and `.breezy/state.db`. Use one process per installation. The health endpoint is `GET /healthz`.
4. For Nest, use [the deployment instructions](#nest). For another host, update all three URLs in [the Slack manifest](slack-manifest.json) to the HTTPS endpoint for your deployment.
5. In [Slack Apps](https://api.slack.com/apps), select the **existing** Breezy app and save a copy of its manifest. Merge the supplied features, bot and user scopes and settings into **App Manifest**. Preserve unrelated settings. Save, verify the request URL, and reinstall or request workspace approval for the scopes. Update the bot token on the host if Slack issues a replacement. Invite the bot to the intended channels and try `!status` in a DM.

## Nest

The [systemd unit](deploy/breezy.service) runs as `breezy` and listens on `0.0.0.0:8083` behind Nest's proxy. In [Nest Dashboard](https://dashboard.hackclub.app), open **Domains** and point `breezy.fazin.hackclub.app` at port `8083`. Check [the public health endpoint](https://breezy.fazin.hackclub.app/healthz) for `ok`. Slack sends events, actions and the help command to `https://breezy.fazin.hackclub.app/slack/events`.

The Rust process uses a single-threaded Tokio runtime. Release builds use link-time optimization and share system SQLite with FTS5 and time zone data. The deployment script checks the new binary on Nest with `--check-runtime` before replacing files. This verifies the dependencies using a temporary in-memory database. It makes no Slack or OpenAI requests.

The idle scheduler wakes every five minutes for housekeeping. Adding a task, adding a CI watch or collecting four observation candidates wakes it immediately. Personal reminders have their own timer, so a long scheduled AI call cannot block them. In-flight job handles stay in memory. Budgets, retry receipts for actionable events, reminders and schedules persist on disk. One image can render or upload at a time. Busy image requests consume no image quota.

To redeploy from a compatible Linux x86-64 build host with the Nest SSH host key already verified, run the following from the project root. This replaces Breezy's binaries, unit and environment file while retaining its state. The deploy script reads plain `KEY=value` lines and uses port 8083 regardless of local `PORT`.

```sh
NEST_SSH=fazin@hackclub.app NEST_KEY="$HOME/.ssh/id_ed25519_nest" ./deploy/nest.sh
```

On Nest, use `systemctl status breezy` and `journalctl -u breezy -n 40` for diagnostics. Secrets live in root-only `/etc/breezy.env`, state in `/var/lib/breezy/.breezy/`. To stop serving, use `systemctl disable --now breezy` and remove its domain route. To roll back, redeploy a previous Rust build with the same configuration.

## Cost, data and limits

- Images use [GPT-Image 2.6 Flare](https://developers.openai.com/api/docs/models/gpt-image-2.6-flare) at medium quality and complexity. A short test prompt used 23 input and 1,449 output tokens. At $5 and $30 per million respectively, that is $0.043585 per image, or about $0.87 for 20. The monthly image allowance is $1.50 within the overall $25 budget. The first limit reached stops new renders. A provider attempt counts even if the result is uncertain or Slack cannot deliver the file. A denied budget reservation uses no quota.

- Short, simple prompts go to GPT-6.1 Terra. GPT-6.2 Sol handles standard and complex work, with higher reasoning effort for deep tasks and code. GPT-6 Luna uses the [Decisions API](https://developers.openai.com/api/docs/guides/decisions) for ambiguous thread replies and selected direct prompts. It sees a short excerpt of the previous answer only for thread participation checks. Clear writing, debugging, planning and explanation requests skip the extra routing call. It can select public skills such as image generation, web search and thread summaries. It cannot select privileged actions.
- The service reserves estimated OpenAI costs in SQLite before each request. It stops admitting requests that would take the estimate above $23.75 in a UTC calendar month, leaving $1.25 of the $25 allowance in reserve. Uncertain failures retain their reservation. This is a local estimate starting at deployment. Other API clients, prior usage and Instabox costs are excluded. Review [provider pricing](https://developers.openai.com/api/docs/pricing) when changing models or rates.
- Ordinary follow-ups send the latest exchange and at most one older exchange chosen by keyword overlap. Deep work and requests referring to multiple exchanges can use up to four pairs. Context selection uses up to 4,800 bytes of recent exchanges. A participant can pick up another member’s question and answer in the same channel thread. DMs, preferences, approvals and saved personal notes are separate. Leaving resets the shared window. Summaries send a thread excerpt. Reviews and fixes send selected repository content. Keep secrets out of prompts and files.
- Equivalent explanation phrasings can reuse a recent answer from an uninterrupted run of standalone concept questions for 15 minutes in the same thread for the same user, topic, style and notes. This is conservative phrase normalization. Breezy sends stable prompt cache keys to OpenAI. If estimated spending exceeds $20 or the projection exceeds $23.75, standard chat uses Terra. Short, simple deep requests use less reasoning when spending is high. Stable web answers can be shared within a thread for 15 minutes. Time-sensitive phrases bypass reuse. Matching concurrent searches share a single provider call. DM reuse is isolated by requester.
- For append-only recaps, a verified prefix of the same eligible excerpts and links allows Breezy to send the last recap and new messages when smaller. It rebuilds after three incremental updates or a changed prefix. Missing citation markers trigger at most one repair call. Marker checks cannot establish factual accuracy.
- Recaps reuse an answer for up to 15 minutes per requester and thread. Breezy first reads Slack again and checks the eligible excerpts, source links and instructions. It skips muted, opted-out, banned, pending and rejecting participants. Lookup and recap coverage is limited to the returned page.
- Personal reminders accept delays of one minute to 30 days, up to ten pending per member and 256 across the workspace. Delivery is best effort. Breezy claims the reminder before sending, so a crash or failed Slack request can lose one. Undelivered entries expire one day after the due time. Opting out deletes your pending reminders.
- Local history and thread tracking expire after seven days of inactivity, votes after 30 days and pending patch contents after ten minutes. Scheduled prompts persist until deleted. Missed runs resume once without replaying a backlog.
- Leave `AI_CHANNEL_ID` unset for general access. Non-owners share 100 AI answers per UTC day with up to five deep requests per person. The service admits four simultaneous jobs. Mentions and DMs are rate-limited by Slack ID.
- Run `cargo test --locked --offline` after fetching dependencies. Ignored live tests contact real services and may incur charges. Run them individually, for example `cargo test --locked live_slack_lookup -- --ignored --nocapture`.

See [the Gorkie audit and roadmap](ROADMAP.md) for remaining work and the proposed evaluation.
