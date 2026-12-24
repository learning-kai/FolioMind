use crate::extractor::{truncate_chars, ExtractedItem};
use crate::models::{AppConfig, OllamaPlanResponse, OllamaStatus};
use anyhow::{Context, Result};
use chrono::Local;
use serde_json::{json, Value};
use std::time::Duration;

pub fn is_openai_provider(cfg: &AppConfig) -> bool {
    cfg.ai_provider.trim().eq_ignore_ascii_case("openai")
}

fn openai_endpoint(base_url: &str, suffix: &str) -> String {
    let b = base_url.trim().trim_end_matches('/');
    if b.ends_with(suffix) {
        b.to_string()
    } else {
        format!("{b}{suffix}")
    }
}

pub async fn check_ai_status(cfg: &AppConfig) -> OllamaStatus {
    if is_openai_provider(cfg) {
        let base = cfg.openai_base_url.trim();
        if base.is_empty() {
            return OllamaStatus {
                reachable: false,
                url: String::new(),
                models: vec![],
                error: Some("未填写 OpenAI 兼容接口 Base URL".to_string()),
            };
        }
        let models_url = openai_endpoint(base, "/models");
        let client = crate::config::shared_http_client();
        let mut req = client.get(&models_url).timeout(Duration::from_secs(8));
        if !cfg.openai_api_key.trim().is_empty() {
            req = req.bearer_auth(cfg.openai_api_key.trim());
        }
        match req.send().await {
            Ok(resp) if resp.status().is_success() => {
                let models = resp
                    .json::<Value>()
                    .await
                    .ok()
                    .and_then(|v| {
                        v.get("data").and_then(|d| d.as_array()).map(|arr| {
                            arr.iter()
                                .filter_map(|it| it.get("id").and_then(|n| n.as_str()).map(String::from))
                                .take(80)
                                .collect::<Vec<_>>()
                        })
                    })
                    .unwrap_or_default();
                return OllamaStatus {
                    reachable: true,
                    url: base.to_string(),
                    models,
                    error: None,
                };
            }
            Ok(resp) if resp.status().as_u16() == 404 || resp.status().as_u16() == 405 => {
                // Some OpenAI-compatible gateways omit /models; verify via a minimal chat ping
                let ping_msg = vec![json!({"role": "user", "content": "ping"})];
                match openai_chat_request(
                    base,
                    cfg.openai_api_key.trim(),
                    cfg.openai_model.trim(),
                    ping_msg,
                    false,
                    0.0,
                    Some(4),
                )
                .await
                {
                    Ok(_) => {
                        return OllamaStatus {
                            reachable: true,
                            url: base.to_string(),
                            models: vec![cfg.openai_model.trim().to_string()],
                            error: None,
                        };
                    }
                    Err(e) => {
                        return OllamaStatus {
                            reachable: false,
                            url: base.to_string(),
                            models: vec![],
                            error: Some(e.to_string()),
                        };
                    }
                }
            }
            Ok(resp) => {
                let code = resp.status();
                let body = resp.text().await.unwrap_or_default();
                return OllamaStatus {
                    reachable: false,
                    url: base.to_string(),
                    models: vec![],
                    error: Some(format!("HTTP {code}: {}", truncate_chars(&body, 140))),
                };
            }
            Err(e) => {
                return OllamaStatus {
                    reachable: false,
                    url: base.to_string(),
                    models: vec![],
                    error: Some(e.to_string()),
                };
            }
        }
    }
    check_status(&cfg.ollama_url).await
}

pub async fn check_status(ollama_url: &str) -> OllamaStatus {
    let url = format!("{}/api/tags", ollama_url.trim_end_matches('/'));
    let client = crate::config::shared_http_client();
    match client.get(&url).timeout(Duration::from_secs(5)).send().await {
        Ok(resp) if resp.status().is_success() => match resp.json::<Value>().await {
            Ok(v) => {
                let models = v
                    .get("models")
                    .and_then(|m| m.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|it| it.get("name").and_then(|n| n.as_str()).map(String::from))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                OllamaStatus {
                    reachable: true,
                    url: ollama_url.to_string(),
                    models,
                    error: None,
                }
            }
            Err(e) => OllamaStatus {
                reachable: false,
                url: ollama_url.to_string(),
                models: vec![],
                error: Some(e.to_string()),
            },
        },
        Ok(resp) => OllamaStatus {
            reachable: false,
            url: ollama_url.to_string(),
            models: vec![],
            error: Some(format!("HTTP {}", resp.status())),
        },
        Err(e) => OllamaStatus {
            reachable: false,
            url: ollama_url.to_string(),
            models: vec![],
            error: Some(e.to_string()),
        },
    }
}

fn convert_messages_for_openai(messages: Vec<Value>) -> Vec<Value> {
    messages
        .into_iter()
        .map(|mut msg| {
            if let Some(obj) = msg.as_object_mut() {
                if let Some(imgs) = obj.remove("images").and_then(|v| v.as_array().cloned()) {
                    if !imgs.is_empty() {
                        let text = obj
                            .get("content")
                            .and_then(|c| c.as_str())
                            .unwrap_or("")
                            .to_string();
                        let mut parts = vec![json!({"type": "text", "text": text})];
                        for img in imgs {
                            if let Some(b64) = img.as_str() {
                                let url = if b64.starts_with("data:") {
                                    b64.to_string()
                                } else {
                                    format!("data:image/jpeg;base64,{b64}")
                                };
                                parts.push(json!({
                                    "type": "image_url",
                                    "image_url": { "url": url }
                                }));
                            }
                        }
                        obj.insert("content".to_string(), Value::Array(parts));
                    }
                }
            }
            msg
        })
        .collect()
}

async fn openai_chat_request(
    base_url: &str,
    api_key: &str,
    model: &str,
    messages: Vec<Value>,
    fmt_json: bool,
    temperature: f64,
    max_tokens: Option<u32>,
) -> Result<String> {
    let base = base_url.trim();
    if base.is_empty() {
        anyhow::bail!("OpenAI 兼容接口 Base URL 不能为空");
    }
    let mdl = model.trim();
    if mdl.is_empty() {
        anyhow::bail!("OpenAI 兼容接口模型名称不能为空");
    }
    let url = openai_endpoint(base, "/chat/completions");
    let oai_msgs = convert_messages_for_openai(messages);
    let client = crate::config::shared_http_client();

    let build_payload = |use_json_fmt: bool| {
        let mut p = json!({
            "model": mdl,
            "messages": oai_msgs,
            "stream": false,
            "temperature": temperature
        });
        if use_json_fmt {
            p["response_format"] = json!({ "type": "json_object" });
        }
        if let Some(mt) = max_tokens {
            p["max_tokens"] = json!(mt);
        }
        p
    };

    let mut req = client.post(&url).json(&build_payload(fmt_json));
    if !api_key.is_empty() {
        req = req.bearer_auth(api_key);
    }
    let mut resp = req
        .send()
        .await
        .with_context(|| format!("OpenAI 兼容接口请求失败 ({mdl})"))?;

    // Some OpenAI-compatible gateways/models reject response_format=json_object with HTTP 400
    if fmt_json && resp.status().as_u16() == 400 {
        let mut retry_req = client.post(&url).json(&build_payload(false));
        if !api_key.is_empty() {
            retry_req = retry_req.bearer_auth(api_key);
        }
        if let Ok(r2) = retry_req.send().await {
            resp = r2;
        }
    }

    if !resp.status().is_success() {
        let code = resp.status();
        let body = resp.text().await.unwrap_or_default();
        anyhow::bail!("OpenAI 兼容接口 HTTP {code}: {}", truncate_chars(&body, 240));
    }
    let data: Value = resp.json().await.context("parse OpenAI-compatible JSON body")?;
    let content = data
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|arr| arr.first())
        .and_then(|first| first.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(|c| c.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    Ok(content)
}

/// Unified LLM chat completion entrypoint: routes automatically to either
/// local Ollama or a configured OpenAI-compatible API endpoint.
pub async fn chat_complete(
    cfg: &AppConfig,
    ollama_model: &str,
    vision: bool,
    messages: Vec<Value>,
    fmt_json: bool,
    num_ctx: u32,
    temperature: f64,
    keep_alive: Value,
) -> Result<(String, String)> {
    if is_openai_provider(cfg) {
        let model = if vision && !cfg.openai_vision_model.trim().is_empty() {
            cfg.openai_vision_model.trim().to_string()
        } else {
            cfg.openai_model.trim().to_string()
        };
        let content = openai_chat_request(
            &cfg.openai_base_url,
            cfg.openai_api_key.trim(),
            &model,
            messages,
            fmt_json,
            temperature,
            None,
        )
        .await?;
        return Ok((content, format!("openai:{model}")));
    }
    let content = chat_request(
        &cfg.ollama_url,
        ollama_model,
        messages,
        fmt_json,
        num_ctx,
        temperature,
        keep_alive,
        0,
    )
    .await?;
    Ok((content, ollama_model.to_string()))
}

async fn chat_request(
    ollama_url: &str,
    model: &str,
    messages: Vec<Value>,
    fmt_json: bool,
    num_ctx: u32,
    temperature: f64,
    keep_alive: Value,
    timeout_secs: u64,
) -> Result<String> {
    let url = format!("{}/api/chat", ollama_url.trim_end_matches('/'));
    let mut payload = json!({
        "model": model,
        "messages": messages,
        "stream": false,
        "think": false,
        "keep_alive": keep_alive,
        "options": {
            "temperature": temperature,
            "num_ctx": num_ctx
        }
    });
    if fmt_json {
        payload["format"] = json!("json");
    }

    let _ = timeout_secs;
    let client = crate::config::shared_http_client();
    let resp = client
        .post(&url)
        .json(&payload)
        .send()
        .await
        .with_context(|| format!("Ollama request failed for {model}"))?;
    if !resp.status().is_success() {
        let code = resp.status();
        let body = resp.text().await.unwrap_or_default();
        anyhow::bail!("Ollama HTTP {code}: {}", truncate_chars(&body, 240));
    }
    let data: Value = resp.json().await.context("parse Ollama JSON body")?;
    let content = data
        .get("message")
        .and_then(|m| m.get("content"))
        .and_then(|c| c.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    Ok(content)
}

pub fn parse_json_robust<T: serde::de::DeserializeOwned>(raw: &str) -> Result<T> {
    let trimmed = raw.trim();
    if let Ok(parsed) = serde_json::from_str::<T>(trimmed) {
        return Ok(parsed);
    }
    if let (Some(start), Some(end)) = (trimmed.find('{'), trimmed.rfind('}')) {
        if end > start {
            return serde_json::from_str::<T>(&trimmed[start..=end])
                .context("parse extracted JSON block");
        }
    }
    anyhow::bail!("Model returned non-JSON response: {}", truncate_chars(trimmed, 220))
}

/// Fast 100%-GPU Vision transcriber (`keep_alive: 0` immediately releases VRAM for 27B brain!).
pub async fn transcribe_vision(
    cfg: &AppConfig,
    filename: &str,
    images_b64: &[String],
    extra_hint: &str,
) -> String {
    if images_b64.is_empty() {
        return String::new();
    }
    let prompt = format!(
        "请仔细阅读这 {} 张来自文件 `{filename}` 的画面/页面截图{extra_hint}，输出简洁高信息密度的中文转写报告：\n\
         1. 完整标题 / 顶部大字 / 试卷名或文档名（逐字抄录年份、院校、科目、卷号、姓名）\n\
         2. 文档或图片性质（试卷/证书/合同/模板/个人照片/软件截图等）\n\
         3. 核心正文要点（列出前 5~8 行可见核心文字）\n\
         4. 涉及的人员姓名或课题名称（用于判断本人正式材料还是外部参考范例）。\n\
         只输出客观看到的内容，不要编造。",
        images_b64.len()
    );
    let msg = json!({
        "role": "user",
        "content": prompt,
        "images": images_b64
    });
    match chat_complete(
        cfg,
        &cfg.vision_model,
        true,
        vec![msg],
        false,
        8192,
        0.1,
        json!(0),
    )
    .await
    {
        Ok((txt, _)) => truncate_chars(&txt, 1600),
        Err(e) => format!("（视觉转写失败: {e}）"),
    }
}

/// Classify a screenshot image into (category, concise_title, summary).
pub async fn classify_screenshot(
    cfg: &AppConfig,
    image_b64: &str,
) -> Result<(String, String, String)> {
    let prompt = "请查看这张截图，输出严格 JSON（不要代码块）：\n\
        {\"category\": \"考研错题\" | \"学习笔记\" | \"日常截图\", \"title\": \"简洁中文主题(4~14字，不含日期和扩展名)\", \"summary\": \"20字内一句话要点\"}\n\
        分类规则：考试题目/公式题/错题/试卷截屏 -> 考研错题；课程PPT/代码文档/技术资料/笔记 -> 学习笔记；聊天/网页/软件界面/其他 -> 日常截图。";
    let msg = json!({
        "role": "user",
        "content": prompt,
        "images": [image_b64]
    });
    let (raw, _) = chat_complete(
        cfg,
        &cfg.vision_model,
        true,
        vec![msg],
        true,
        4096,
        0.1,
        json!(0),
    )
    .await?;
    let val: Value = parse_json_robust(&raw)?;
    let cat = val
        .get("category")
        .and_then(|v| v.as_str())
        .unwrap_or("日常截图")
        .trim()
        .to_string();
    let title = val
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("截图")
        .trim()
        .to_string();
    let summary = val
        .get("summary")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    Ok((cat, title, summary))
}

/// Chief-of-Staff Whole-Batch Structured CoT-in-JSON Planner + Warm Self-Critic!
pub async fn plan_batch_chief_of_staff(
    cfg: &AppConfig,
    items: &[ExtractedItem],
    sync_dna: &[String],
    proj_dna: &[String],
    rules_md: &str,
    precedents: &str,
) -> Result<(OllamaPlanResponse, String)> {
    let today = Local::now().format("%Y-%m-%d").to_string();
    let mut items_desc = Vec::with_capacity(items.len());
    for (i, it) in items.iter().enumerate() {
        items_desc.push(format!(
            "### [Item {i}] `{}`\n- 形态: {} | 强代码标记={} | 需保留技术原名={}\n- 深度内容透视:\n{}",
            it.name,
            if it.is_dir { "文件夹" } else { "文件" },
            it.is_code_like,
            it.keep_original_name,
            truncate_chars(&it.preview, 1200)
        ));
    }

    let system_prompt = format!(
        "你是用户的「首席个人知识总管」（FolioMind v3.0 · 本地深度推理引擎）。当前日期：{today}。\n\
         核心诉求：分类慢一点没关系，但必须极准、极聪明、真正懂主人！\n\n\
         【一、用户个人身份、主线与最高优先级铁律（必须 100% 严格遵守！）】\n\
         {}\n\n\
         【二、双总库绝对铁律（绝不放回下载目录！）】\n\
         1. \"PROJECTS\" -> 本地项目代码库（所有项目代码、Git 仓库、脚本、插件、源码包、运维配置）。\n\
            当 target_root=\"PROJECTS\" 时，rel_folder 必须以 01_独立软件与工具、02_考研与学习应用、03_课程与比赛代码、04_脚本与插件、05_服务器与API历史工程 之一开头。\n\
         2. \"SYNC\" -> 云端同步文档总库（日常文档、学习/科研/工作/简历/证书/合同/照片等）。\n\
            当 target_root=\"SYNC\" 时，rel_folder 必须以 `{}` 或 `{}` 开头。\n\n\
         【三、首席总管深度推理协议（先在 JSON 推理字段中严谨分析，再决定最终路径与文件名！）】\n\
         1. 先判归属（ownership_analysis）：判断是「主人本人正式材料」、「外部参考模板/范例」、「他人文件」还是「信息残缺模糊文件」。外部参考绝不混入主人正式提交目录！\n\
         2. 目录 DNA 对比与防重复铁律（folder_dna_comparison）：对比最接近的 2 个目录 DNA（看 [已有: ...] 画像）。若【实时目录 DNA】中已存在语义高度重合的目录（例如已有 `大四上`、`课程通知`、`毕业设计` 等），**必须直接原样复用已有路径**（`create_new_folder: false`），严禁新建同义重复目录（如已有 `大四上` 却另建 `大四上通知` 或 `大四上学期通知`）；只有在确实没有匹配目录时才新建简短规范的中文专题目录。\n\
         3. 同批成套资料保持内聚，同源不同格式（如 .doc 与 .pdf）放同一目录；相对路径最多 4 级。\n\
         4. 文件名精修：需保留技术原名=true 时保持原名；普通文档若原名含糊/带错字/带 (1) 则据内容起清晰简洁中文名（保留原扩展名）；原名已规范则保持。\n\
         5. 诚实置信度：信息极度残缺无法确定去向时，confidence 必须 < {:.2} 并归入 SYNC 的 `{}\\待人工确认`。\n\n\
         只输出严格 JSON（务必先填 ownership_analysis 和 folder_dna_comparison，再填目标路径与文件名）：\n\
         {{\n\
           \"batch_strategy\": \"一句话整体统筹思路\",\n\
           \"decisions\": [\n\
             {{\n\
               \"index\": 0,\n\
               \"ownership_analysis\": \"判归属与正文依据\",\n\
               \"folder_dna_comparison\": \"对比最接近的2个目录DNA，解释复用或新建\",\n\
               \"target_root\": \"SYNC\",\n\
               \"rel_folder\": \"相对路径(反斜杠分隔)\",\n\
               \"create_new_folder\": false,\n\
               \"new_name\": \"最终文件名.ext\",\n\
               \"confidence\": 0.95,\n\
               \"summary\": \"25字以内精准摘要\",\n\
               \"tags\": [\"标签1\", \"标签2\"],\n\
               \"reason\": \"一句清晰总结理由\"\n\
             }}\n\
           ]\n\
         }}",
        truncate_chars(rules_md, 3400),
        cfg.university_subdir,
        cfg.daily_subdir,
        cfg.confidence_threshold,
        cfg.daily_subdir
    );

    let prec_block = if precedents.is_empty() {
        String::new()
    } else {
        format!("\n【参考：近期高质量归档范例】\n{precedents}\n")
    };
    let user_content = format!(
        "本次共拖入 {} 项，请结合完整内容与目录 DNA 画像统筹规划最佳归档方案：\n\n{}{}\n【实时目录 DNA 1: SYNC】\n{}\n\n【实时目录 DNA 2: PROJECTS】\n{}",
        items.len(),
        items_desc.join("\n\n"),
        prec_block,
        sync_dna.join("\n"),
        if proj_dna.is_empty() { "(空)".to_string() } else { proj_dna.join("\n") }
    );

    let messages = vec![
        json!({"role": "system", "content": system_prompt}),
        json!({"role": "user", "content": user_content}),
    ];

    let mut used_model = if is_openai_provider(cfg) {
        format!("openai:{}", cfg.openai_model.trim())
    } else {
        cfg.brain_model.clone()
    };
    let mut plan: OllamaPlanResponse = match chat_complete(
        cfg,
        &cfg.brain_model,
        false,
        messages.clone(),
        true,
        cfg.num_ctx,
        0.15,
        json!("10m"),
    )
    .await
    .and_then(|(raw, mdl)| {
        used_model = mdl;
        parse_json_robust(&raw)
    })
    {
        Ok(p) => p,
        Err(_) if !is_openai_provider(cfg) => {
            let (raw, mdl) = chat_complete(
                cfg,
                &cfg.fallback_model,
                false,
                messages.clone(),
                true,
                cfg.num_ctx,
                0.15,
                json!("5m"),
            )
            .await?;
            used_model = mdl;
            parse_json_robust(&raw)?
        }
        Err(e) => return Err(e),
    };

    // Stage 3: Warm Structured Self-Critic when creating new folder or confidence < threshold
    let needs_audit = cfg.enable_self_critic
        && !plan.decisions.is_empty()
        && plan
            .decisions
            .iter()
            .any(|d| d.create_new_folder || d.confidence < cfg.critic_threshold);

    if needs_audit {
        let critic_prompt = format!(
            "你现在切换为「首席复核审查官」，请对上面的初稿方案做 5 条红线复核：\n\
             1) 有没有把外部参考/通用模板/他人文档混进了主人本人的正式提交目录？\n\
             2) 拟新建的目录是否真有必要，还是 SYNC 目录 DNA 中已有更贴切的现成目录可直接复用？\n\
             3) 代码/脚本/Git项目是否全部进了 PROJECTS（且以 01_~05_ 分类开头），文档是否全部进了 SYNC？\n\
             4) 同批次关联成套文件是否内聚在同一个专题目录？\n\
             5) 信息极度残缺的模糊文件是否诚实给了 confidence < {:.2} 并放入 `{}\\待人工确认`？\n\
             请先在顶层 `audit_notes` 字段写明核查结论（无误保留，发现漏洞直接修正），输出完整严格 JSON。",
            cfg.confidence_threshold, cfg.daily_subdir
        );
        let mut audit_msgs = messages;
        audit_msgs.push(json!({"role": "assistant", "content": serde_json::to_string(&plan)?}));
        audit_msgs.push(json!({"role": "user", "content": critic_prompt}));

        let audit_ollama_model = used_model.strip_prefix("openai:").unwrap_or(&used_model);
        if let Ok((raw, _)) = chat_complete(
            cfg,
            audit_ollama_model,
            false,
            audit_msgs,
            true,
            cfg.num_ctx,
            0.1,
            json!("10m"),
        )
        .await
        {
            if let Ok(audited) = parse_json_robust::<OllamaPlanResponse>(&raw) {
                if audited.decisions.len() == items.len() {
                    plan = audited;
                }
            }
        }
    }

    Ok((plan, used_model))
}
