//! Provider layer: one entry point (`stream_turn`) with adapters for each
//! API family. All adapters stream, report live deltas, and return a
//! normalized `Turn`.

pub mod anthropic;
pub mod failover;
pub mod gemini;
pub mod models;
pub mod openai;

use crate::types::{Message, StreamDelta, ToolSpec, Turn};
use anyhow::{anyhow, Result};
use futures_util::StreamExt;
use serde::Serialize;
use serde_json::{json, Value};

/// How a provider is called.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Anthropic,
    Gemini,
    /// OpenAI Chat Completions, or an API that copies it.
    OpenAi,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProviderInfo {
    pub id: String,
    pub name: String,
    pub needs_key: bool,
    /// Built-in model list, used until the live list arrives or when the
    /// provider can't be reached.
    pub models: Vec<String>,
    pub key_url: String,
    #[serde(skip)]
    pub kind: Kind,
    /// API base for OpenAI-compatible providers. For providers whose address
    /// the user sets (local servers, custom endpoints) this is the default.
    pub base_url: String,
    /// Settings field holding a user-set base URL, if the address can change.
    pub url_setting: Option<&'static str>,
    /// Runs on the user's machine (no key, shown as connected).
    pub local: bool,
    /// Supports tool calling. Without it the model can chat but not act.
    pub tools: bool,
    /// Added by the user in Settings (name, base URL and key are theirs).
    pub custom: bool,
}

fn p(id: &str, name: &str, kind: Kind, base_url: &str, key_url: &str, models: &[&str]) -> ProviderInfo {
    ProviderInfo {
        id: id.into(),
        name: name.into(),
        needs_key: true,
        models: models.iter().map(|m| m.to_string()).collect(),
        key_url: key_url.into(),
        kind,
        base_url: base_url.into(),
        url_setting: None,
        local: false,
        tools: true,
        custom: false,
    }
}

fn local(id: &str, name: &str, url_setting: &'static str, base_url: &str, key_url: &str, models: &[&str]) -> ProviderInfo {
    ProviderInfo { needs_key: false, url_setting: Some(url_setting), local: true, ..p(id, name, Kind::OpenAi, base_url, key_url, models) }
}

/// A server the user runs (vLLM, llama.cpp, Jan…). Its address is kept in
/// `provider_urls` and defaults to `base_url`.
fn server(id: &str, name: &str, base_url: &str, docs: &str) -> ProviderInfo {
    local(id, name, "provider_urls", base_url, docs, &[])
}

/// A hosted provider whose address includes the user's account, resource
/// or workspace. `template` shows the shape, with the parts to fill in
/// between angle brackets, and is never called as is.
fn account(id: &str, name: &str, template: &str, key_url: &str) -> ProviderInfo {
    ProviderInfo { url_setting: Some("provider_urls"), ..p(id, name, Kind::OpenAi, template, key_url, &[]) }
}

/// An address the user still has to fill in (it holds a `<placeholder>`).
pub fn is_template(url: &str) -> bool {
    url.contains('<')
}

/// A provider the user added in Settings.
pub fn from_custom(c: &crate::settings::CustomProvider) -> ProviderInfo {
    let name = if c.name.trim().is_empty() { "Custom provider" } else { c.name.trim() };
    let models: Vec<&str> = c.models.iter().map(|m| m.trim()).filter(|m| !m.is_empty()).collect();
    ProviderInfo { needs_key: false, custom: true, ..p(&c.id, name, Kind::OpenAi, c.base_url.trim(), "", &models) }
}

/// Built-in providers followed by the ones the user added.
pub fn all(s: &crate::settings::Settings) -> Vec<ProviderInfo> {
    let mut list = catalog();
    list.extend(s.custom_providers.iter().filter(|c| !c.id.is_empty()).map(from_custom));
    list
}

pub fn catalog() -> Vec<ProviderInfo> {
    use Kind::*;
    vec![
        p("anthropic", "Anthropic", Anthropic, "", "https://console.anthropic.com/settings/keys", &["claude-opus-5-5", "claude-sonnet-5-5", "claude-haiku-5-5", "claude-fable-5-2"]),
        p("openai", "OpenAI", OpenAi, "https://api.openai.com/v1", "https://platform.openai.com/api-keys", &["gpt-5", "gpt-5-mini", "o4-mini", "gpt-4.1"]),
        p("gemini", "Google Gemini", Gemini, "", "https://aistudio.google.com/apikey", &["gemini-2.5-pro", "gemini-2.5-flash"]),
        p("openrouter", "OpenRouter", OpenAi, "https://openrouter.ai/api/v1", "https://openrouter.ai/keys", &["anthropic/claude-sonnet-5-5", "openai/gpt-5", "google/gemini-2.5-pro"]),
        p("groq", "Groq", OpenAi, "https://api.groq.com/openai/v1", "https://console.groq.com/keys", &["openai/gpt-oss-120b", "moonshotai/kimi-k2-instruct", "llama-3.3-70b-versatile", "qwen/qwen3-32b"]),
        p("abacus", "Abacus.AI (RouteLLM)", OpenAi, "https://routellm.abacus.ai/v1", "https://abacus.ai/app/route-llm-apis", &["route-llm", "gpt-5", "claude-sonnet-4-5", "gemini-2.5-pro"]),
        p("mistral", "Mistral", OpenAi, "https://api.mistral.ai/v1", "https://console.mistral.ai/api-keys", &["mistral-large-latest", "mistral-medium-latest", "codestral-latest", "devstral-medium-latest"]),
        p("deepseek", "DeepSeek", OpenAi, "https://api.deepseek.com/v1", "https://platform.deepseek.com/api_keys", &["deepseek-chat", "deepseek-reasoner"]),
        p("xai", "xAI (Grok)", OpenAi, "https://api.x.ai/v1", "https://console.x.ai", &["grok-4", "grok-code-fast-1", "grok-3-mini"]),
        p("together", "Together AI", OpenAi, "https://api.together.xyz/v1", "https://api.together.ai/settings/api-keys", &["moonshotai/Kimi-K2-Instruct", "Qwen/Qwen3-Coder-480B-A35B-Instruct-FP8", "meta-llama/Llama-3.3-70B-Instruct-Turbo"]),
        p("fireworks", "Fireworks AI", OpenAi, "https://api.fireworks.ai/inference/v1", "https://fireworks.ai/account/api-keys", &["accounts/fireworks/models/kimi-k2-instruct", "accounts/fireworks/models/qwen3-coder-480b-a35b-instruct", "accounts/fireworks/models/deepseek-v3p1"]),
        p("cerebras", "Cerebras", OpenAi, "https://api.cerebras.ai/v1", "https://cloud.cerebras.ai", &["gpt-oss-120b", "qwen-3-coder-480b", "llama-3.3-70b"]),
        ProviderInfo { tools: false, ..p("perplexity", "Perplexity", OpenAi, "https://api.perplexity.ai", "https://www.perplexity.ai/account/api/keys", &["sonar-pro", "sonar", "sonar-reasoning-pro"]) },
        p("cohere", "Cohere", OpenAi, "https://api.cohere.ai/compatibility/v1", "https://dashboard.cohere.com/api-keys", &["command-a-03-2025", "command-r-plus-08-2024", "command-r-08-2024"]),
        p("deepinfra", "DeepInfra", OpenAi, "https://api.deepinfra.com/v1/openai", "https://deepinfra.com/dash/api_keys", &["Qwen/Qwen3-Coder-480B-A35B-Instruct", "moonshotai/Kimi-K2-Instruct", "meta-llama/Llama-3.3-70B-Instruct"]),
        p("huggingface", "Hugging Face", OpenAi, "https://router.huggingface.co/v1", "https://huggingface.co/settings/tokens", &["openai/gpt-oss-120b", "Qwen/Qwen3-Coder-480B-A35B-Instruct", "deepseek-ai/DeepSeek-V3.1"]),
        p("sambanova", "SambaNova", OpenAi, "https://api.sambanova.ai/v1", "https://cloud.sambanova.ai/apis", &["DeepSeek-V3.1", "Meta-Llama-3.3-70B-Instruct", "gpt-oss-120b"]),
        p("nebius", "Nebius Token Factory", OpenAi, "https://api.tokenfactory.nebius.com/v1", "https://tokenfactory.nebius.com", &["Qwen/Qwen3-Coder-480B-A35B-Instruct", "deepseek-ai/DeepSeek-V3", "openai/gpt-oss-120b"]),
        p("novita", "Novita AI", OpenAi, "https://api.novita.ai/openai/v1", "https://novita.ai/settings/key-management", &["moonshotai/kimi-k2-instruct", "qwen/qwen3-coder-480b-a35b-instruct", "deepseek/deepseek-v3.1"]),
        p("moonshot", "Moonshot (Kimi)", OpenAi, "https://api.moonshot.ai/v1", "https://platform.moonshot.ai/console/api-keys", &["kimi-k2-turbo-preview", "kimi-k2-0905-preview", "kimi-latest"]),
        p("zai", "Z.ai (GLM)", OpenAi, "https://api.z.ai/api/paas/v4", "https://z.ai/manage-apikey/apikey-list", &["glm-4.6", "glm-4.5", "glm-4.5-air"]),
        p("qwen", "Alibaba Qwen", OpenAi, "https://dashscope-intl.aliyuncs.com/compatible-mode/v1", "https://modelstudio.console.alibabacloud.com/?tab=playground#/api-key", &["qwen3-coder-plus", "qwen3-max", "qwen-plus"]),
        // Routers and gateways: one key, many model makers.
        p("poe", "Poe", OpenAi, "https://api.poe.com/v1", "https://poe.com/api_key", &["Claude-Sonnet-4.5", "GPT-5", "Gemini-2.5-Pro"]),
        p("vercel", "Vercel AI Gateway", OpenAi, "https://ai-gateway.vercel.sh/v1", "https://vercel.com/d?to=%2F%5Bteam%5D%2F%7E%2Fai%2Fapi-keys", &["anthropic/claude-sonnet-4.5", "openai/gpt-5", "google/gemini-2.5-pro"]),
        p("requesty", "Requesty", OpenAi, "https://router.requesty.ai/v1", "https://app.requesty.ai/api-keys", &[]),
        p("helicone", "Helicone AI Gateway", OpenAi, "https://ai-gateway.helicone.ai/v1", "https://us.helicone.ai/settings/api-keys", &[]),
        p("zenmux", "ZenMux", OpenAi, "https://zenmux.ai/api/v1", "https://zenmux.ai/settings/keys", &[]),
        p("fastrouter", "FastRouter", OpenAi, "https://go.fastrouter.ai/api/v1", "https://fastrouter.ai", &[]),
        p("llmgateway", "LLM Gateway", OpenAi, "https://api.llmgateway.io/v1", "https://llmgateway.io/dashboard", &[]),
        p("kilo", "Kilo Gateway", OpenAi, "https://api.kilo.ai/api/gateway", "https://app.kilo.ai", &[]),
        p("aihubmix", "AIHubMix", OpenAi, "https://aihubmix.com/v1", "https://aihubmix.com/token", &[]),
        p("aimlapi", "AI/ML API", OpenAi, "https://api.aimlapi.com/v1", "https://aimlapi.com/app/keys", &[]),
        p("302ai", "302.AI", OpenAi, "https://api.302.ai/v1", "https://dash.302.ai/apis/list", &[]),
        p("cometapi", "CometAPI", OpenAi, "https://api.cometapi.com/v1", "https://api.cometapi.com/console/token", &[]),
        p("nanogpt", "NanoGPT", OpenAi, "https://nano-gpt.com/api/v1", "https://nano-gpt.com/api", &[]),
        p("vivgrid", "Vivgrid", OpenAi, "https://api.vivgrid.com/v1", "https://vivgrid.com", &[]),
        p("submodel", "SubModel", OpenAi, "https://llm.submodel.ai/v1", "https://submodel.ai", &[]),
        p("cortecs", "Cortecs", OpenAi, "https://api.cortecs.ai/v1", "https://cortecs.ai", &[]),
        // Inference clouds for open models.
        p("nvidia", "NVIDIA NIM", OpenAi, "https://integrate.api.nvidia.com/v1", "https://build.nvidia.com/settings/api-keys", &["moonshotai/kimi-k2-instruct", "qwen/qwen3-coder-480b-a35b-instruct", "openai/gpt-oss-120b"]),
        p("hyperbolic", "Hyperbolic", OpenAi, "https://api.hyperbolic.xyz/v1", "https://app.hyperbolic.ai/settings", &[]),
        p("featherless", "Featherless AI", OpenAi, "https://api.featherless.ai/v1", "https://featherless.ai/account/api-keys", &[]),
        p("baseten", "Baseten", OpenAi, "https://inference.baseten.co/v1", "https://app.baseten.co/settings/api_keys", &[]),
        p("friendli", "FriendliAI", OpenAi, "https://api.friendli.ai/serverless/v1", "https://friendli.ai/suite/setting/tokens", &[]),
        p("chutes", "Chutes", OpenAi, "https://llm.chutes.ai/v1", "https://chutes.ai/app/api", &[]),
        p("siliconflow", "SiliconFlow", OpenAi, "https://api.siliconflow.com/v1", "https://cloud.siliconflow.com/account/ak", &["deepseek-ai/DeepSeek-V3.1", "Qwen/Qwen3-Coder-480B-A35B-Instruct", "moonshotai/Kimi-K2-Instruct"]),
        p("siliconflow-cn", "SiliconFlow (China)", OpenAi, "https://api.siliconflow.cn/v1", "https://cloud.siliconflow.cn/account/ak", &["deepseek-ai/DeepSeek-V3.1", "Qwen/Qwen3-Coder-480B-A35B-Instruct", "moonshotai/Kimi-K2-Instruct"]),
        p("nscale", "Nscale", OpenAi, "https://inference.api.nscale.com/v1", "https://console.nscale.com", &[]),
        p("parasail", "Parasail", OpenAi, "https://api.parasail.io/v1", "https://www.saas.parasail.io/keys", &[]),
        p("crusoe", "Crusoe", OpenAi, "https://api.inference.crusoecloud.com/v1", "https://console.crusoecloud.com", &[]),
        p("gmi", "GMI Cloud", OpenAi, "https://api.gmi-serving.com/v1", "https://console.gmicloud.ai", &[]),
        p("coreweave", "CoreWeave (W&B Inference)", OpenAi, "https://api.inference.wandb.ai/v1", "https://wandb.ai/authorize", &[]),
        p("inference-net", "Inference.net", OpenAi, "https://api.inference.net/v1", "https://inference.net/dashboard/api-keys", &[]),
        p("ionet", "io.net Intelligence", OpenAi, "https://api.intelligence.io.solutions/api/v1", "https://ai.io.net/ai/api-keys", &[]),
        p("synthetic", "Synthetic", OpenAi, "https://api.synthetic.new/openai/v1", "https://synthetic.new/user-settings/api", &[]),
        p("nearai", "NEAR AI Cloud", OpenAi, "https://cloud-api.near.ai/v1", "https://cloud.near.ai", &[]),
        p("publicai", "PublicAI", OpenAi, "https://api.publicai.co/v1", "https://platform.publicai.co", &[]),
        p("clarifai", "Clarifai", OpenAi, "https://api.clarifai.com/v2/ext/openai/v1", "https://clarifai.com/settings/security", &[]),
        p("venice", "Venice AI", OpenAi, "https://api.venice.ai/api/v1", "https://venice.ai/settings/api", &[]),
        p("ollama-cloud", "Ollama Cloud", OpenAi, "https://ollama.com/v1", "https://ollama.com/settings/keys", &["gpt-oss:120b", "qwen3-coder:480b", "deepseek-v3.1:671b"]),
        // Clouds.
        p("digitalocean", "DigitalOcean Gradient", OpenAi, "https://inference.do-ai.run/v1", "https://cloud.digitalocean.com/gen-ai/model-access-keys", &[]),
        p("scaleway", "Scaleway", OpenAi, "https://api.scaleway.ai/v1", "https://console.scaleway.com/iam/api-keys", &[]),
        p("ovhcloud", "OVHcloud AI Endpoints", OpenAi, "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1", "https://endpoints.ai.cloud.ovh.net", &[]),
        p("vultr", "Vultr Inference", OpenAi, "https://api.vultrinference.com/v1", "https://my.vultr.com/inference/", &[]),
        p("berget", "Berget AI", OpenAi, "https://api.berget.ai/v1", "https://berget.ai", &[]),
        p("evroc", "evroc Think", OpenAi, "https://models.think.evroc.com/v1", "https://docs.evroc.com/products/think/think.html", &[]),
        p("cloudferro", "CloudFerro Sherlock", OpenAi, "https://api-sherlock.cloudferro.com/openai/v1", "https://sherlock.cloudferro.com", &[]),
        p("huawei-maas", "Huawei Cloud MaaS", OpenAi, "https://api-ap-southeast-1.modelarts-maas.com/openai/v1", "https://console-intl.huaweicloud.com/modelarts/", &[]),
        account("cloudflare", "Cloudflare Workers AI", "https://api.cloudflare.com/client/v4/accounts/<account-id>/ai/v1", "https://dash.cloudflare.com/profile/api-tokens"),
        account("databricks", "Databricks", "https://<workspace-host>/serving-endpoints", "https://docs.databricks.com/aws/en/dev-tools/auth/pat"),
        // Model makers.
        p("meta-llama", "Meta Llama API", OpenAi, "https://api.llama.com/compat/v1", "https://llama.developer.meta.com/api-keys", &["Llama-4-Maverick-17B-128E-Instruct-FP8", "Llama-4-Scout-17B-16E-Instruct-FP8", "Llama-3.3-70B-Instruct"]),
        p("codestral", "Mistral Codestral", OpenAi, "https://codestral.mistral.ai/v1", "https://console.mistral.ai/codestral", &["codestral-latest"]),
        p("minimax", "MiniMax", OpenAi, "https://api.minimax.io/v1", "https://platform.minimax.io/user-center/basic-information/interface-key", &["MiniMax-M2"]),
        p("inception", "Inception (Mercury)", OpenAi, "https://api.inceptionlabs.ai/v1", "https://platform.inceptionlabs.ai/dashboard/api-keys", &["mercury-coder", "mercury"]),
        p("reka", "Reka", OpenAi, "https://api.reka.ai/v1", "https://platform.reka.ai/apikeys", &[]),
        p("upstage", "Upstage (Solar)", OpenAi, "https://api.upstage.ai/v1", "https://console.upstage.ai/api-keys", &["solar-pro2"]),
        p("xiaomi", "Xiaomi MiMo", OpenAi, "https://api.xiaomimimo.com/v1", "https://platform.xiaomimimo.com", &[]),
        p("v0", "v0 (Vercel)", OpenAi, "https://api.v0.dev/v1", "https://v0.dev/chat/settings/keys", &["v0-1.5-md"]),
        p("zai-coding", "Z.ai Coding Plan", OpenAi, "https://api.z.ai/api/coding/paas/v4", "https://z.ai/manage-apikey/apikey-list", &["glm-4.6", "glm-4.5-air"]),
        p("stepfun", "StepFun", OpenAi, "https://api.stepfun.ai/v1", "https://platform.stepfun.ai", &[]),
        // China.
        p("qwen-cn", "Alibaba Qwen (China)", OpenAi, "https://dashscope.aliyuncs.com/compatible-mode/v1", "https://bailian.console.aliyun.com/?tab=model#/api-key", &["qwen3-coder-plus", "qwen3-max", "qwen-plus"]),
        p("moonshot-cn", "Moonshot (Kimi, China)", OpenAi, "https://api.moonshot.cn/v1", "https://platform.moonshot.cn/console/api-keys", &["kimi-k2-turbo-preview", "kimi-k2-0905-preview", "kimi-latest"]),
        p("zhipu", "Zhipu AI (BigModel)", OpenAi, "https://open.bigmodel.cn/api/paas/v4", "https://open.bigmodel.cn/usercenter/apikeys", &["glm-4.6", "glm-4.5", "glm-4.5-air"]),
        p("zhipu-coding", "Zhipu AI Coding Plan", OpenAi, "https://open.bigmodel.cn/api/coding/paas/v4", "https://open.bigmodel.cn/usercenter/apikeys", &["glm-4.6", "glm-4.5-air"]),
        p("stepfun-cn", "StepFun (China)", OpenAi, "https://api.stepfun.com/v1", "https://platform.stepfun.com", &[]),
        p("volcengine", "Volcengine Ark (Doubao)", OpenAi, "https://ark.cn-beijing.volces.com/api/v3", "https://console.volcengine.com/ark/region:ark+cn-beijing/apiKey", &[]),
        p("qianfan", "Baidu Qianfan (ERNIE)", OpenAi, "https://qianfan.baidubce.com/v2", "https://console.bce.baidu.com/iam/#/iam/apikey/list", &[]),
        p("modelscope", "ModelScope", OpenAi, "https://api-inference.modelscope.cn/v1", "https://modelscope.cn/my/myaccesstoken", &[]),
        p("qiniu", "Qiniu AI", OpenAi, "https://api.qnaigc.com/v1", "https://portal.qiniu.com/ai-inference/api-key", &[]),
        p("ant-ling", "Ant Ling (Bailing)", OpenAi, "https://api.ant-ling.com/v1", "https://developer.ant-ling.com", &[]),
        local("ollama", "Ollama (local)", "ollama_base_url", "http://localhost:11434/v1", "https://ollama.com/library", &["qwen3-coder", "llama3.3", "gpt-oss"]),
        local("lmstudio", "LM Studio (local)", "lmstudio_base_url", "http://localhost:1234/v1", "https://lmstudio.ai/docs/app/api", &[]),
        server("vllm", "vLLM (local)", "http://localhost:8000/v1", "https://docs.vllm.ai/en/latest/serving/openai_compatible_server.html"),
        server("sglang", "SGLang (local)", "http://localhost:30000/v1", "https://docs.sglang.ai"),
        server("llamacpp", "llama.cpp server (local)", "http://localhost:8080/v1", "https://github.com/ggml-org/llama.cpp/tree/master/tools/server"),
        server("jan", "Jan (local)", "http://localhost:1337/v1", "https://jan.ai/docs"),
        server("localai", "LocalAI (local)", "http://localhost:8080/v1", "https://localai.io"),
        server("docker-model-runner", "Docker Model Runner (local)", "http://localhost:12434/engines/v1", "https://docs.docker.com/ai/model-runner/"),
        server("lemonade", "Lemonade (local)", "http://localhost:8000/api/v1", "https://lemonade-server.ai"),
        server("koboldcpp", "KoboldCpp (local)", "http://localhost:5001/v1", "https://github.com/LostRuins/koboldcpp"),
        server("textgen-webui", "Text Generation WebUI (local)", "http://localhost:5000/v1", "https://github.com/oobabooga/text-generation-webui"),
        server("gpt4all", "GPT4All (local)", "http://localhost:4891/v1", "https://docs.gpt4all.io"),
        ProviderInfo { local: false, ..server("litellm", "LiteLLM proxy", "http://localhost:4000/v1", "https://docs.litellm.ai/docs/simple_proxy") },
        ProviderInfo { local: false, ..local("custom", "Custom (OpenAI-compatible)", "custom_base_url", "", "", &[]) },
    ]
}

/// A built-in provider that runs on the user's machine.
pub fn is_local(id: &str) -> bool {
    catalog().iter().any(|p| p.id == id && p.local)
}

/// A built-in or user-added provider by id.
pub fn info(id: &str) -> Option<ProviderInfo> {
    info_in(id, &crate::settings::load())
}

pub fn info_in(id: &str, s: &crate::settings::Settings) -> Option<ProviderInfo> {
    catalog()
        .into_iter()
        .find(|p| p.id == id)
        .or_else(|| s.custom_providers.iter().find(|c| c.id == id).map(from_custom))
}

/// The base URL to call for a provider: the user's setting when the address
/// can change, otherwise the built-in one.
pub fn base_url(id: &str, s: &crate::settings::Settings) -> Option<String> {
    let p = info_in(id, s)?;
    let set = p.url_setting.map(|f| s.base_url(id, f)).unwrap_or_default();
    let url = if set.trim().is_empty() { p.base_url.clone() } else { set.trim().to_string() };
    (!url.is_empty() && !is_template(&url)).then(|| url.trim_end_matches('/').to_string())
}

#[derive(Clone)]
pub struct TurnRequest<'a> {
    pub provider: &'a str,
    pub model: &'a str,
    pub system: &'a str,
    pub messages: &'a [Message],
    pub tools: &'a [ToolSpec],
    pub api_key: Option<String>,
    pub base_url: Option<String>,
    /// Thinking level from settings ("off" … "max"); "high" keeps each API's default behaviour.
    pub thinking: &'a str,
    /// The chat this request belongs to, so a provider can keep its cache warm.
    pub session_id: &'a str,
    pub saving: Saving,
}

/// Token-saving options from settings. Only the Anthropic adapter uses them;
/// OpenAI and Gemini cache repeated prefixes on their own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Saving {
    /// Cache the conversation as well as the system prompt.
    pub cache: bool,
    pub long_context: LongContext,
    /// Input tokens at which `long_context` kicks in.
    pub long_context_at: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LongContext {
    #[default]
    Off,
    /// Server-side context editing: old tool results are replaced by a stub.
    ClearTools,
    /// Server-side compaction: older turns are replaced by a summary.
    Compact,
}

impl Saving {
    pub fn from_settings(s: &crate::settings::Settings) -> Self {
        Self {
            cache: s.prompt_cache,
            long_context: match s.long_context.as_str() {
                "clear_tools" => LongContext::ClearTools,
                "compact" => LongContext::Compact,
                _ => LongContext::Off,
            },
            long_context_at: s.long_context_at.max(50_000),
        }
    }
}

pub async fn stream_turn(
    http: &reqwest::Client,
    req: TurnRequest<'_>,
    on_delta: &mut (dyn FnMut(StreamDelta) + Send),
) -> Result<Turn> {
    let p = info(req.provider).ok_or_else(|| anyhow!("Unknown provider: {}", req.provider))?;
    let key = req.api_key.clone().filter(|k| !k.is_empty());
    let need_key = || key.clone().ok_or_else(|| anyhow!("No API key set for {}. Add one in Settings.", p.name));
    match p.kind {
        Kind::Anthropic => anthropic::stream(http, &need_key()?, &req, on_delta).await,
        Kind::Gemini => gemini::stream(http, &need_key()?, &req, on_delta).await,
        Kind::OpenAi => {
            let base = req
                .base_url
                .clone()
                .filter(|b| !b.is_empty())
                .or_else(|| (!p.base_url.is_empty()).then(|| p.base_url.clone()))
                .filter(|b| !is_template(b))
                .ok_or_else(|| anyhow!("Set a base URL for {} in Settings.", p.name))?;
            let key = if p.needs_key { Some(need_key()?) } else { key.clone() };
            // A provider without tool calling can still chat.
            let no_tools: [ToolSpec; 0] = [];
            let req = TurnRequest { tools: if p.tools { req.tools } else { &no_tools }, ..req };
            openai::stream(http, base.trim_end_matches('/'), key.as_deref(), p.id == "openai", &req, on_delta).await
        }
    }
}

/// Read a tool call's arguments. Models sometimes wrap them in a code fence,
/// encode the object twice (a JSON string holding JSON), or add text after
/// it. Anything that still isn't an object goes to the tool layer as
/// `__invalid`, which asks the model to retry.
pub fn parse_tool_input(raw: &str) -> Value {
    let mut t = raw.trim();
    if t.is_empty() {
        return json!({});
    }
    if let Some(rest) = t.strip_prefix("```") {
        t = rest.trim_start_matches(|c: char| c.is_ascii_alphabetic()).trim();
        t = t.strip_suffix("```").unwrap_or(t).trim();
    }
    let first = || serde_json::Deserializer::from_str(t).into_iter::<Value>().next().and_then(|r| r.ok());
    match serde_json::from_str::<Value>(t).ok().or_else(first) {
        Some(Value::Null) => json!({}),
        Some(v @ Value::Object(_)) => v,
        Some(Value::String(inner)) => match serde_json::from_str::<Value>(&inner) {
            Ok(v @ Value::Object(_)) => v,
            _ => json!({"__invalid": raw}),
        },
        _ => json!({"__invalid": raw}),
    }
}

/// Make a tool call id safe for APIs that only take `[A-Za-z0-9_-]`
/// (Anthropic), so a chat started on another provider keeps working.
pub fn safe_id(id: &str) -> String {
    let s: String = id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect();
    if s.is_empty() { "call".into() } else { s }
}

/// Tool calls written into the reply text instead of the API's tool-call
/// field. Local servers and some hosts don't parse every model's format, so
/// the model "calls" a tool and nothing happens. Reads the common formats:
/// Hermes/Qwen `<tool_call>{json}</tool_call>`, Qwen3-Coder
/// `<function=name><parameter=k>v</parameter></function>`, Llama
/// `<function=name>{json}</function>` and Mistral `[TOOL_CALLS][...]`.
/// Only names in `known` count. Returns the text with the calls removed.
pub fn calls_in_text(text: &str, known: &[ToolSpec]) -> Option<(String, Vec<(String, Value)>)> {
    use std::sync::OnceLock;
    static TAG: OnceLock<regex::Regex> = OnceLock::new();
    static FUNC: OnceLock<regex::Regex> = OnceLock::new();
    static PARAM: OnceLock<regex::Regex> = OnceLock::new();
    if known.is_empty() || !(text.contains("<tool_call>") || text.contains("<function=") || text.contains("[TOOL_CALLS]")) {
        return None;
    }
    let tag = TAG.get_or_init(|| regex::Regex::new(r"(?s)<tool_call>(.*?)(?:</tool_call>|$)").unwrap());
    let func = FUNC.get_or_init(|| regex::Regex::new(r"(?s)<function=([A-Za-z0-9_.:-]+)>(.*?)(?:</function>|$)").unwrap());
    let param = PARAM.get_or_init(|| regex::Regex::new(r"(?s)<parameter=([^>]+)>(.*?)</parameter>").unwrap());
    let is_known = |n: &str| known.iter().any(|t| t.name == n);
    let from_json = |v: &Value| -> Option<(String, Value)> {
        let name = v["name"].as_str().or_else(|| v["function"]["name"].as_str())?;
        let args = v.get("arguments").or_else(|| v.get("parameters")).or_else(|| v["function"].get("arguments")).cloned().unwrap_or(json!({}));
        let args = match args {
            Value::String(s) => parse_tool_input(&s),
            v => v,
        };
        is_known(name).then(|| (name.to_string(), args))
    };
    let from_func = |name: &str, body: &str| -> Option<(String, Value)> {
        if !is_known(name) {
            return None;
        }
        let body = body.trim();
        if body.starts_with('{') {
            return Some((name.to_string(), parse_tool_input(body)));
        }
        let mut args = serde_json::Map::new();
        for c in param.captures_iter(body) {
            let v = c[2].trim_matches('\n');
            let val = match serde_json::from_str::<Value>(v.trim()) {
                Ok(j) if !j.is_string() => j,
                _ => Value::String(v.to_string()),
            };
            args.insert(c[1].trim().to_string(), val);
        }
        Some((name.to_string(), Value::Object(args)))
    };

    let mut calls = vec![];
    let mut rest = text.to_string();
    if text.contains("<tool_call>") {
        for c in tag.captures_iter(text) {
            let inner = c[1].trim();
            let call = match serde_json::from_str::<Value>(inner) {
                Ok(v) => from_json(&v),
                Err(_) => func.captures(inner).and_then(|f| from_func(&f[1], &f[2])),
            };
            calls.extend(call);
        }
        rest = tag.replace_all(&rest, "").to_string();
    } else if text.contains("<function=") {
        for f in func.captures_iter(text) {
            calls.extend(from_func(&f[1], &f[2]));
        }
        rest = func.replace_all(&rest, "").to_string();
    } else if let Some(i) = text.find("[TOOL_CALLS]") {
        let after = text[i + "[TOOL_CALLS]".len()..].trim();
        let v = serde_json::Deserializer::from_str(after).into_iter::<Value>().next().and_then(|r| r.ok());
        match v {
            Some(Value::Array(a)) => calls.extend(a.iter().filter_map(from_json)),
            Some(v @ Value::Object(_)) => calls.extend(from_json(&v)),
            _ => {}
        }
        rest = text[..i].to_string();
    }
    (!calls.is_empty()).then(|| (rest.trim().to_string(), calls))
}

/// Minimal Server-Sent Events reader over a reqwest response.
pub struct Sse {
    stream: futures_util::stream::BoxStream<'static, reqwest::Result<bytes::Bytes>>,
    buf: Vec<u8>,
}

#[allow(dead_code)]
pub struct SseEvent {
    pub event: String,
    pub data: String,
}

impl Sse {
    pub fn new(resp: reqwest::Response) -> Self {
        Self { stream: resp.bytes_stream().boxed(), buf: Vec::new() }
    }

    pub async fn next(&mut self) -> Result<Option<SseEvent>> {
        loop {
            if let Some(ev) = self.take_event() {
                return Ok(Some(ev));
            }
            match self.stream.next().await {
                Some(chunk) => self.buf.extend_from_slice(&chunk?),
                None => {
                    // Flush a trailing event without a blank line.
                    if !self.buf.is_empty() {
                        self.buf.extend_from_slice(b"\n\n");
                        if let Some(ev) = self.take_event() {
                            return Ok(Some(ev));
                        }
                    }
                    return Ok(None);
                }
            }
        }
    }

    fn take_event(&mut self) -> Option<SseEvent> {
        loop {
            let (end, sep) = find_boundary(&self.buf)?;
            let raw: Vec<u8> = self.buf.drain(..end + sep).collect();
            let text = String::from_utf8_lossy(&raw[..end]);
            let mut event = String::new();
            let mut data = String::new();
            for line in text.lines() {
                if let Some(v) = line.strip_prefix("event:") {
                    event = v.trim().to_string();
                } else if let Some(v) = line.strip_prefix("data:") {
                    if !data.is_empty() {
                        data.push('\n');
                    }
                    data.push_str(v.strip_prefix(' ').unwrap_or(v));
                }
            }
            if !data.is_empty() || !event.is_empty() {
                return Some(SseEvent { event, data });
            }
        }
    }
}

fn find_boundary(buf: &[u8]) -> Option<(usize, usize)> {
    let a = buf.windows(2).position(|w| w == b"\n\n").map(|i| (i, 2));
    let b = buf.windows(4).position(|w| w == b"\r\n\r\n").map(|i| (i, 4));
    match (a, b) {
        (Some(x), Some(y)) => Some(if x.0 <= y.0 { x } else { y }),
        (x, y) => x.or(y),
    }
}

/// The message inside an API error body, or the body itself.
pub fn error_message(body: &str) -> String {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| {
            v.pointer("/error/message")
                .or_else(|| v.pointer("/0/error/message"))
                .or_else(|| v.get("message"))
                .and_then(|m| m.as_str().map(String::from))
        })
        .unwrap_or_else(|| body.to_string())
}

/// Turn a non-2xx response into a readable error.
pub async fn check(resp: reqwest::Response, provider: &str) -> Result<reqwest::Response> {
    if resp.status().is_success() {
        return Ok(resp);
    }
    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    Err(failover::ApiError { provider: provider.to_string(), status, message: error_message(&body) }.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::*;
    use std::io::{Read, Write};

    /// Serve one canned SSE response on a random port; returns the base URL.
    fn serve(body: &'static str) -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut buf = [0u8; 65536];
            let _ = s.read(&mut buf);
            let resp = format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\n\r\n{}", body.len(), body);
            s.write_all(resp.as_bytes()).unwrap();
        });
        format!("http://{addr}")
    }

    fn req<'a>(provider: &'a str, base: Option<String>, msgs: &'a [Message], tools: &'a [ToolSpec]) -> TurnRequest<'a> {
        TurnRequest { provider, model: "m", system: "sys", messages: msgs, tools, api_key: Some("k".into()), base_url: base, thinking: "high", session_id: "", saving: Saving::default() }
    }

    #[tokio::test]
    async fn openai_compatible_stream_with_tool_call() {
        let base = serve(concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"Let me look\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c1\",\"function\":{\"name\":\"read_file\",\"arguments\":\"{\\\"pa\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"th\\\":\\\"a.rs\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
            "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":5}}\n\n",
            "data: [DONE]\n\n"
        ));
        let msgs = vec![Message::user_text("hi")];
        let tools = crate::tools::specs();
        let mut text = String::new();
        let turn = stream_turn(&reqwest::Client::new(), req("custom", Some(base), &msgs, &tools), &mut |d| {
            if let StreamDelta::Text(t) = d {
                text.push_str(&t)
            }
        })
        .await
        .unwrap();
        assert_eq!(text, "Let me look");
        assert_eq!(turn.stop, StopReason::ToolUse);
        assert_eq!(turn.usage.output_tokens, 5);
        match &turn.content[1] {
            Block::ToolUse { id, name, input, .. } => {
                assert_eq!(id, "c1");
                assert_eq!(name, "read_file");
                assert_eq!(input["path"], "a.rs");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[tokio::test]
    async fn openai_compatible_output_limit() {
        let tools = crate::tools::specs();
        let msgs = vec![Message::user_text("hi")];
        for (body, stop) in [
            // Cut while writing, while thinking, and while writing a call.
            ("data: {\"choices\":[{\"delta\":{\"content\":\"half\"},\"finish_reason\":\"length\"}]}\n\ndata: [DONE]\n\n", StopReason::MaxTokens),
            ("data: {\"choices\":[{\"delta\":{\"reasoning\":\"hm\"},\"finish_reason\":\"length\"}]}\n\ndata: [DONE]\n\n", StopReason::MaxTokens),
            ("data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c1\",\"function\":{\"name\":\"write_file\",\"arguments\":\"{\\\"pa\"}}]},\"finish_reason\":\"length\"}]}\n\ndata: [DONE]\n\n", StopReason::MaxTokens),
            // Closed in the middle of the reasoning, without a reason.
            ("data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"hm\"}}]}\n\n", StopReason::MaxTokens),
            // Servers that never send a reason still finish normally.
            ("data: {\"choices\":[{\"delta\":{\"content\":\"done\"}}]}\n\n", StopReason::EndTurn),
        ] {
            let turn = stream_turn(&reqwest::Client::new(), req("custom", Some(serve(body)), &msgs, &tools), &mut |_| {}).await.unwrap();
            assert_eq!(turn.stop, stop, "{body}");
        }
    }

    #[tokio::test]
    async fn retries_without_reasoning_when_host_rejects_it() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        std::thread::spawn(move || {
            let err = "{\"error\":{\"message\":\"Unrecognized request argument supplied: reasoning_effort\"}}";
            let ok = "data: {\"choices\":[{\"delta\":{\"content\":\"hi\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
            for (status, ctype, body) in [("400 Bad Request", "application/json", err), ("200 OK", "text/event-stream", ok)] {
                let (mut s, _) = l.accept().unwrap();
                let mut buf = vec![0u8; 65536];
                let n = s.read(&mut buf).unwrap();
                tx.send(String::from_utf8_lossy(&buf[..n]).to_string()).unwrap();
                let resp = format!("HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                s.write_all(resp.as_bytes()).unwrap();
            }
        });
        let msgs = vec![Message::user_text("hi")];
        let tools: Vec<ToolSpec> = vec![];
        let mut r = req("custom", Some(format!("http://{addr}")), &msgs, &tools);
        r.model = "deepseek-r1";
        let turn = stream_turn(&reqwest::Client::new(), r, &mut |_| {}).await.unwrap();
        assert!(matches!(&turn.content[0], Block::Text { text } if text == "hi"));
        assert!(rx.recv().unwrap().contains("reasoning_effort"));
        assert!(!rx.recv().unwrap().contains("reasoning_effort"));
    }

    #[test]
    fn catalog_is_large_and_well_formed() {
        let list = catalog();
        assert!(list.len() > 100, "only {} providers", list.len());
        let mut ids = std::collections::HashSet::new();
        for p in &list {
            assert!(ids.insert(p.id.clone()), "duplicate provider id {}", p.id);
            assert_eq!(p.id, p.id.to_lowercase(), "{}", p.id);
            if p.kind == Kind::OpenAi && p.id != "custom" {
                let ok = p.base_url.starts_with("https://") || p.base_url.starts_with("http://localhost:");
                assert!(ok, "{} has base URL {}", p.id, p.base_url);
                assert!(!p.base_url.ends_with('/'), "{}", p.id);
            }
        }
        assert!(ids.contains("poe"));
    }

    #[test]
    fn per_provider_addresses() {
        let mut s = crate::settings::Settings::default();
        assert_eq!(base_url("vllm", &s).as_deref(), Some("http://localhost:8000/v1"));
        // An address with a placeholder isn't called until the user fills it in.
        assert_eq!(base_url("cloudflare", &s), None);
        s.provider_urls.insert("vllm".into(), "http://gpu-box:8000/v1/".into());
        s.provider_urls.insert("cloudflare".into(), "https://api.cloudflare.com/client/v4/accounts/abc/ai/v1".into());
        assert_eq!(base_url("vllm", &s).as_deref(), Some("http://gpu-box:8000/v1"));
        assert_eq!(base_url("cloudflare", &s).as_deref(), Some("https://api.cloudflare.com/client/v4/accounts/abc/ai/v1"));
        assert_eq!(base_url("poe", &s).as_deref(), Some("https://api.poe.com/v1"));
    }

    #[test]
    fn custom_providers_resolve_by_id() {
        let mut s = crate::settings::Settings::default();
        s.custom_providers.push(crate::settings::CustomProvider {
            id: "custom-work".into(),
            name: " Work gateway ".into(),
            base_url: "https://llm.example.com/v1/".into(),
            models: vec!["big-model".into(), " ".into()],
        });
        let p = info_in("custom-work", &s).unwrap();
        assert_eq!(p.name, "Work gateway");
        assert!(p.custom && !p.needs_key && p.tools);
        assert_eq!(p.models, ["big-model"]);
        assert_eq!(base_url("custom-work", &s).as_deref(), Some("https://llm.example.com/v1"));
        assert!(all(&s).iter().any(|p| p.id == "custom-work"));
        assert!(info_in("custom-gone", &s).is_none());
    }

    #[tokio::test]
    async fn anthropic_stream_with_thinking_and_tool() {
        let base = serve(concat!(
            "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":12}}}\n\n",
            "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"\"}}\n\n",
            "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"plan\"}}\n\n",
            "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"signature_delta\",\"signature\":\"SIG\"}}\n\n",
            "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
            "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"text_delta\",\"text\":\"On it.\"}}\n\n",
            "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":2,\"content_block\":{\"type\":\"tool_use\",\"id\":\"tu1\",\"name\":\"list_dir\",\"input\":{}}}\n\n",
            "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":2,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"path\\\": \\\"src\\\"}\"}}\n\n",
            "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":{\"output_tokens\":40}}\n\n",
            "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"
        ));
        std::env::set_var("CASYLUM_ANTHROPIC_BASE", base);
        let msgs = vec![Message::user_text("hi")];
        let tools = crate::tools::specs();
        let turn = stream_turn(&reqwest::Client::new(), req("anthropic", None, &msgs, &tools), &mut |_| {}).await.unwrap();
        assert_eq!(turn.stop, StopReason::ToolUse);
        assert_eq!(turn.usage.input_tokens, 12);
        assert!(matches!(&turn.content[0], Block::Thinking { thinking, signature } if thinking == "plan" && signature.as_deref() == Some("SIG")));
        assert!(matches!(&turn.content[1], Block::Text { text } if text == "On it."));
        assert!(matches!(&turn.content[2], Block::ToolUse { input, .. } if input["path"] == "src"));
    }
}
