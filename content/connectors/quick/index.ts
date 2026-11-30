import { type ConfigSchema, type Creds, type Language, fail, pick, unknownAction } from "sdk/connectors/index.ts";
import { assistant } from "sdk/connectors/contracts.ts";
import { type Asked, ask } from "./chat.ts";
import { heldBy } from "./login.ts";

export { signIn } from "./login.ts";

export const config: ConfigSchema = {
  client_name: { required: true, default: "AmazonQuick-Desktop", description: "The name the OIDC client registers with" },
  oidc_user_agent: {
    required: true,
    default: "Boto3/1.43.121 md/Botocore#1.43.121 md/awscrt#0.32.2 ua/2.1 os/macos#27.2.0 md/arch#arm64 lang/python#3.12.15 md/pyimpl#CPython m/Z,D,b cfg/retry-mode#legacy Botocore/1.43.121",
    description: "The user agent of the OIDC requests",
  },
  social_url: { required: true, default: "https://quick.aws.com/sn?qwSurface={surface}", description: "Where the personal sign-in starts, with {surface}" },
  enterprise_url: {
    required: true,
    default: "https://quicksight.aws.amazon.com/sn/start/app-integrations/quickwork-enterprise-login?qwSurface={surface}",
    description: "Where the enterprise sign-in starts, with {surface}",
  },
  discovery: { required: true, default: "social", choices: ["social", "enterprise"], description: "Which sign-in starts" },
  surface: { required: true, default: "desktop:{nonce}:{port}:{version}", description: "The surface the sign-in names, with {nonce}, {port} and {version}" },
  app_version: { required: true, default: "1.2.4759", description: "The desktop app version sent" },
  surface_type: { required: true, default: "QUICK_WORK_DESKTOP_MAC", description: "The surface type sent" },
  oidc_url: { required: true, default: "https://oidc.{region}.amazonaws.com", description: "The OIDC service, with {region}" },
  scopes: { required: true, default: "quicksight:read_write", description: "The OAuth scopes, separated by spaces" },
  loopback_port: { required: true, default: "18093", description: "The port the sign-in listens on" },
  redirect: { required: true, default: "http://127.0.0.1:{port}", description: "Where the sign-in returns, with {port}" },
  chat_path: { required: true, default: "/streaming/quickwork-chat-bidirectional-stream", description: "The chat stream path" },
  chat_user_agent: {
    required: true,
    default: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) AWSQuick/1.2.4759 Chrome/150.0.7871.250 Electron/43.8.7 Safari/537.36",
    description: "The user agent of the chat stream",
  },
  chat_origin: { required: true, default: "file://", description: "The origin of the chat stream" },
  channel: { required: true, default: "prod", description: "The channel sent" },
  modes: { required: true, default: "fast smart advanced", description: "The answer modes, separated by spaces" },
  default_mode: { required: true, default: "smart", description: "The answer mode used when none is asked" },
  timezone: { required: true, default: "America/Sao_Paulo", description: "The time zone sent" },
  locale: { required: true, default: "pt-BR", description: "The locale sent" },
  answer_seconds: { required: true, default: "240", description: "How long an answer may take, in seconds" },
};

export function provider() {
  return { schema_version: 2, name: "Amazon Quick", logo: "logo.svg", capabilities: ["assistant"], auth: { kind: "loopback" }, actions: assistant() };
}

export function presentation({ language }: { language: Language }) {
  return {
    description: pick(language, "Your Amazon Quick account", "Tu cuenta de Amazon Quick", "Sua conta Amazon Quick"),
    group: "assistant",
    group_label: pick(language, "Assistants", "Asistentes", "Assistentes"),
    button: pick(language, "Sign in with Amazon Quick", "Entrar con Amazon Quick", "Entrar com o Amazon Quick"),
    site: pick(language, "Amazon Quick", "de Amazon Quick", "do Amazon Quick"),
    choose_title: pick(language, "Amazon Quick account", "Cuenta de Amazon Quick", "Conta do Amazon Quick"),
    hidden: false,
  };
}

function signedIn(creds: Creds) {
  return heldBy(creds.token) ?? fail("auth", "sign in to Amazon Quick again");
}

export function call({ action, args, creds }: { action: string; args: Record<string, unknown>; creds: Creds }, ctx) {
  if (action === "assistant.ask") return ask(ctx, signedIn(creds), (args ?? {}) as Asked);
  return unknownAction(action);
}

export function accounts({ creds }: { creds: Creds }) {
  const held = signedIn(creds);
  const account = held.account === "" ? held.tenant_url.replace(/^https:\/\//, "").split(".")[0] : held.account;
  return [{ id: `quick-${account}`, label: `Amazon Quick · ${account}`, settings: {} }];
}
