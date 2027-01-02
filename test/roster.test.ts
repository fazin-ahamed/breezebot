import { expect, test } from "bun:test";
import { setConsent } from "../src/core/people";
import type { Turn } from "../src/core/turn";
import { projectRoster, wantsRoster } from "../src/tools/roster";
import { world, NETIC, BOT, OWNER } from "./harness";

const args = { project: "phantom", role: "reviewer" };
const home = "CPHANTOM0";
function turn(): Turn {
  return {
    user: NETIC,
    userName: "Netic",
    channel: "CGENERAL1",
    channelType: "channel",
    ts: "1780000000.123456",
    text: "compile a list of phantom reviewers",
    files: [],
    actionToken: "event",
    isOwner: false,
    isDM: false,
    signal: AbortSignal.timeout(10000),
    privateSources: new Set(),
    groups: new Set(),
    progress: async () => {},
    cards: [],
    uploads: [],
  };
}
test("the Phantom request runs one roster tool and one synthesis, not the grant guide", async () => {
  const w = await world([{ tool: "project_roster", args }, { text: "i found one team contact." }]);
  const call = w.app.slack.call;
  w.app.slack.call = (async (method: string, params: any, opts: any) => {
    if (method === "usergroups.list")
      return { usergroups: [{ name: "Phantom Team", is_usergroup: true, id: "S1", user_count: 1 }] };
    if (method === "usergroups.users.list") return { users: [OWNER] };
    return call(method, params, opts);
  }) as any;
  await w.say(NETIC, "<@" + BOT + "> compile a list of phantom reviewers");
  const turns = w.sent.filter((s) => s.url.endsWith("/responses"));
  expect(turns).toHaveLength(2);
  expect(turns[0]!.body.tools.map((t: any) => t.name)).toEqual(["project_roster"]);
  expect(turns[0]!.body.tool_choice.name).toBe("project_roster");
  expect(turns[1]!.body.tools ?? []).toHaveLength(0);
  expect(JSON.stringify(turns[1]!.body.input)).toContain("Phantom Team");
  expect(JSON.stringify(turns[1]!.body.input)).toContain("contactsOnly");
  expect(wantsRoster("who reviews for crossroads?")).toBe(true);
  expect(wantsRoster("list the mentors for #forge")).toBe(true);
  for (const query of [
    "review my repo",
    "what are phantom's rates?",
    "who can become a reviewer?",
    "dm the team",
    "list github reviewers",
  ])
    expect(wantsRoster(query)).toBe(false);
});

test("only distinct, sourced public evidence, with contacts separate and chat text excluded", async () => {
  const { app } = await world();
  setConsent(app, "UDENIED01", false);
  app.config.ownerSearchToken = "never-use";
  const base = app.slack.call,
    requests: any[] = [];
  const hit = (author_user_id: string, content: string, channel_id = home) => ({
    author_user_id,
    content,
    channel_id,
    message_ts: "1780000000.123456",
  });
  const posts = [
    hit("UCLAIM001", "hi phantom reviewer here. i never use ai in reviews."),
    hit("UCLAIM001", "im a phantom reviewer now"),
    hit("UCLAIM002", "i review for phantom", "COTHER001"),
    hit("UDECLINE1", "i'm not a phantom reviewer"),
    hit("UPENDING1", "i’m a phantom reviewer but haven't onboarded yet"),
    hit("UFORMER01", "i'm a phantom reviewer"),
    hit("UFORMER01", "i'm no longer a phantom reviewer"),
    hit("UQUOTED01", "> hi phantom reviewer here"),
    hit("UOTHERS01", "she said: i'm a phantom reviewer"),
    hit("UDENIED01", "i'm a phantom reviewer"),
    hit("UFOO00001", "i'm a phantom reviewer", "GSECRET01"),
    hit("UFOO00002", "i'm a phantom reviewer", "CSHARED01"),
    hit("UFOO00003", "reviewer here", "COTHER001"),
    hit("UPRIVATE1", "i'm a phantom reviewer", "CUNKNOWN1"),
    hit("UFAKE0001", "i'm a phantom reviewer applicant"),
  ];
  const groups = [
    "Phantom Team",
    "Phantom Reviewers",
    "Phantom Organizers",
    "Phantom Lore Team",
    "Phantom 2 Reviewers",
    "Phantom Reviewers",
  ].map((name, i) => ({ id: i, name, is_usergroup: true, is_visible: i !== 5, user_count: 2 }));
  app.slack.call = (async (method: string, p: any, opts: any) => {
    requests.push({ method, p, opts });
    if (method === "usergroups.list") return { usergroups: groups };
    if (method === "usergroups.users.list")
      return {
        users: [
          ["UCONTACT1", "UCLAIM001"],
          ["ULISTED01", "UBOTBOT01", "UEXTERN01", "UDELETED1"],
          ["UORG00001", "UDENIED01"],
        ][p.usergroup] ?? ["UWRONG001"],
      };
    if (method === "assistant.search.context")
      return {
        results: {
          channels: [{ name: "phantom", permalink: "https://hackclub.slack.com/archives/" + home }],
          messages: posts,
          users: [{ user_id: "UTITLE001" }, { user_id: "UOTHERS01" }],
        },
      };
    if (method === "conversations.info") {
      if (p.channel === "CUNKNOWN1") throw Error();
      return {
        channel: {
          id: p.channel,
          name: p.channel === home ? "phantom" : "other",
          is_private: p.channel === "GSECRET01",
          is_ext_shared: p.channel === "CSHARED01",
          is_member: true,
          properties: { tabs: [{ data: { file_id: "FCANVAS01" } }, { data: { file_id: "FHIDDEN01" } }] },
        },
      };
    }
    if (method === "pins.list")
      return {
        items: [{ message: { user: OWNER, text: "*Reviewers*: <@UPINNED01>, <@UDENIED01>", ts: "1780000000.000001" } }],
      };
    if (method === "files.info")
      return {
        file: {
          id: p.file,
          channels: [home],
          user: OWNER,
          is_public: p.file === "FCANVAS01",
          filetype: "quip",
          url_private: p.file,
        },
      };
    if (method === "users.info")
      return {
        user: {
          id: p.user,
          is_bot: p.user === "UBOTBOT01",
          is_stranger: p.user === "UEXTERN01",
          deleted: p.user === "UDELETED1",
          profile: {
            display_name: p.user,
            title: p.user === "UTITLE001" ? "Phantom reviewer" : p.user === "UOTHERS01" ? "Former Phantom reviewer" : "",
            email: "private@example.org",
          },
        },
      };
    return base(method, p, opts);
  }) as any;
  const downloads: string[] = [];
  app.slack.download = async (url) => {
    downloads.push(url);
    return new TextEncoder().encode('<p>Reviewers: <a href="https://hackclub.slack.com/team/UCANVAS01">Ada</a></p>');
  };
  const result: any = await projectRoster.run(args, { app, turn: turn() });
  expect(result.matches.map((x: any) => x.name).sort()).toEqual([
    "UCANVAS01",
    "UCLAIM001",
    "UCLAIM002",
    "ULISTED01",
    "UPINNED01",
    "UTITLE001",
  ]);
  expect(result.matches.find((x: any) => x.name === "UCLAIM001")).toMatchObject({
    basis: "self-report",
    link: "https://hackclub.slack.com/archives/CPHANTOM0/p1780000000123456",
  });
  expect(result.contactsOnly.map((x: any) => x.name).sort()).toEqual(["UCONTACT1", "UORG00001"]);
  expect(result.groups).toHaveLength(3);
  expect(result.limitations).toContain("canvas");
  expect(downloads).toEqual(["FCANVAS01"]);
  expect(JSON.stringify(result)).not.toMatch(/private@example|never use ai|UDENIED|SECRET|SHARED|UBOTBOT|UFAKE/);
  expect(
    requests
      .filter((r) => r.method === "assistant.search.context")
      .every(
        (r) => r.p.action_token === "event" && JSON.stringify(r.p.channel_types) === '["public_channel"]' && !r.opts.token,
      ),
  ).toBe(true);
  expect(requests.some((r) => r.p.user === "UDENIED01")).toBe(false);
});

test("unavailable sources, denied channels and cancellation fail closed", async () => {
  const { app } = await world();
  app.config.ownerSearchToken = "not-for-this-user";
  const t = turn();
  t.actionToken = undefined;
  const log: string[] = [];
  const call = app.slack.call;
  app.slack.call = (async (method: string, p: any) => {
    log.push(method);
    if (method === "usergroups.list") throw Error("missing_scope");
    return call(method, p);
  }) as any;
  expect(await projectRoster.run({ ...args, project: "<#GSECRET01|phantom>" }, { app, turn: t })).toHaveProperty("error");
  expect(log).toEqual(["conversations.info"]);
  const result: any = await projectRoster.run(args, { app, turn: t });
  expect(result.matches).toEqual([]);
  expect(result.limitations).toContain("workspace groups");
  expect(result.limitations).toContain("workspace message search");
  expect(log).not.toContain("assistant.search.context");
  expect(log).not.toContain("auth.test");
  t.signal = AbortSignal.abort();
  await expect(projectRoster.run(args, { app, turn: t })).rejects.toThrow();
});

test("a public channel becoming private mid-lookup invalidates the evidence", async () => {
  const { app } = await world();
  let checks = 0;
  app.slack.call = (async (method: string) => {
    if (method === "conversations.info")
      return {
        channel: {
          id: home,
          name: "phantom",
          is_private: ++checks > 1,
          is_member: true,
          topic: { value: "Reviewers:\n• <@UCLAIM001>" },
        },
      };
    if (method === "users.info") return { user: { id: "UCLAIM001", profile: { display_name: "hidden reviewer" } } };
    return {};
  }) as any;
  const result: any = await projectRoster.run({ ...args, project: "<#CPHANTOM0|phantom>" }, { app, turn: turn() });
  expect(checks).toBe(2);
  expect(result.error).toContain("visibility");
  expect(JSON.stringify(result)).not.toContain("hidden reviewer");
});
