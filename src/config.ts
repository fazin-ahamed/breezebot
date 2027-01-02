// All settings come from the environment. Names match the Rust service so the
// same /etc/breezy.env works for both.
const env = (k: string, d = "") => (process.env[k] ?? d).trim();
const list = (k: string) => env(k).split(",").map((s) => s.trim()).filter(Boolean);

export interface Config {
  slackBotToken: string;
  signingSecret: string;
  teamId: string;
  ownerId: string;
  ownerSearchToken: string;
  publicProfile: string;
  welcomeChannel: string;
  aiChannel: string;
  logsChannel: string;
  optInChannel: string;
  openaiKey: string;
  model: string;
  quickModel: string;
  memoryModel: string;
  decisionModel: string;
  embeddingModel: string;
  imageModel: string;
  githubToken: string;
  githubRepos: string[];
  githubAppSlug: string;
  githubClientId: string;
  githubClientSecret: string;
  credentialsKey: string;
  instaboxKey: string;
  instaboxMachine: string;
  testCommand: string;
  agentmailKey: string;
  agentmailInbox: string;
  selfRepo: string;
  port: number;
  bind: string;
  origin: string;
  dataDir: string;
}

export function loadConfig(overrides: Partial<Config> = {}): Config {
  return {
    slackBotToken: env("SLACK_BOT_TOKEN"),
    signingSecret: env("SLACK_SIGNING_SECRET"),
    teamId: env("SLACK_TEAM_ID"),
    ownerId: env("SLACK_OWNER_ID"),
    ownerSearchToken: env("SLACK_OWNER_SEARCH_TOKEN"),
    publicProfile: env("BREEZY_PUBLIC_PROFILE"),
    welcomeChannel: env("CHANNEL_ID"),
    aiChannel: env("AI_CHANNEL_ID"),
    logsChannel: env("LOGS_CHANNEL"),
    optInChannel: env("OPT_IN_CHANNEL"),
    openaiKey: env("OPENAI_API_KEY"),
    model: env("OPENAI_MODEL", "gpt-6.2-sol"),
    quickModel: env("OPENAI_QUICK_MODEL", "gpt-6.1-terra"),
    memoryModel: env("OPENAI_MEMORY_MODEL", "gpt-6.1-terra"),
    decisionModel: "gpt-6-luna",
    embeddingModel: env("OPENAI_EMBEDDING_MODEL", "text-embedding-3-small"),
    imageModel: "gpt-image-2.6-flare",
    githubToken: env("GITHUB_TOKEN"),
    githubRepos: list("GITHUB_REPOS"),
    githubAppSlug: env("GITHUB_APP_SLUG"),
    githubClientId: env("GITHUB_APP_CLIENT_ID"),
    githubClientSecret: env("GITHUB_APP_CLIENT_SECRET"),
    credentialsKey: env("CREDENTIALS_KEY"),
    instaboxKey: env("INSTABOX_API_KEY"),
    instaboxMachine: env("INSTABOX_MACHINE_ID"),
    testCommand: env("BREEZY_SELF_TEST_COMMAND"),
    agentmailKey: env("AGENTMAIL_API_KEY"),
    agentmailInbox: env("AGENTMAIL_INBOX"),
    selfRepo: env("BREEZY_SELF_REPO", "fazin-ahamed/breezebot"),
    port: Number(env("PORT", "3000")),
    bind: env("BREEZY_BIND", "127.0.0.1"),
    origin: env("BREEZY_ORIGIN", "https://breezy.fazin.hackclub.app"),
    dataDir: env("BREEZY_DATA", env("STATE_DIRECTORY", "./data")),
    ...overrides,
  };
}
