//! HMAC signing, UTF-8 byte-safe truncation, and Feishu/WeCom/Markdown notification renderers.
use super::{FEISHU_CARD_MAX_CHARS, NotificationEvent, WECOM_MARKDOWN_MAX_BYTES};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

type HmacSha256 = Hmac<Sha256>;

/// Feishu custom bot HMAC-SHA256 signature (RFC-0010 §5.1):
/// `Base64(HMAC-SHA256(key = "<timestamp>\n<secret>", msg = ""))`.
pub fn feishu_hmac_sign(timestamp_secs: i64, secret: &str) -> String {
    let string_to_sign = format!("{timestamp_secs}\n{secret}");
    let mut mac =
        HmacSha256::new_from_slice(string_to_sign.as_bytes()).expect("HMAC accepts any key size");
    mac.update(b"");
    BASE64.encode(mac.finalize().into_bytes())
}

/// Generic Webhook HMAC-SHA256 signature header value (RFC-0010 §5.3):
/// `sha256=<hex(HMAC-SHA256(secret, "<timestamp>.<raw_body>"))>`.
pub fn webhook_hmac_signature(secret: &str, timestamp_secs: i64, raw_body: &[u8]) -> String {
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key size");
    mac.update(timestamp_secs.to_string().as_bytes());
    mac.update(b".");
    mac.update(raw_body);
    let digest = mac.finalize().into_bytes();
    let mut hex = String::with_capacity(7 + digest.len() * 2);
    hex.push_str("sha256=");
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

/// Byte-safe UTF-8 truncation guaranteeing valid UTF-8 and `result.len() <= max_bytes` (RFC-0010 §5.2).
pub fn truncate_utf8_bytes(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_string();
    }
    const SUFFIX: &str = "\n...(内容过长已截断)";
    if max_bytes <= SUFFIX.len() {
        let mut end = max_bytes;
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        return text[..end].to_string();
    }
    let budget = max_bytes - SUFFIX.len();
    let mut end = budget;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = String::with_capacity(end + SUFFIX.len());
    out.push_str(&text[..end]);
    out.push_str(SUFFIX);
    out
}

/// Render natural Chinese Markdown body for any notification event (zero internal enum leakage).
pub fn render_event_markdown(event: &NotificationEvent) -> (String, String) {
    match event {
        NotificationEvent::DailyBriefReady {
            report_date,
            as_of_shanghai,
            market_summary,
            macro_lights_line,
            charter_tier,
            position_cap_pct,
            top_mainlines,
            watchlist_lines,
            redline_alerts,
            emerging_clues,
            ..
        } => {
            let title =
                format!("DX 盘后复盘已封存 · {report_date}（{charter_tier} ≤{position_cap_pct}%）");
            let mut lines = vec![
                format!("**截止时点**：{as_of_shanghai}"),
                format!("**市场温度**：{market_summary}"),
                format!("**宏观三灯**：{macro_lights_line}"),
            ];
            if !top_mainlines.is_empty() {
                lines.push("\n**核心主线 Top3**".into());
                for m in top_mainlines {
                    lines.push(format!("- {m}"));
                }
            }
            if !watchlist_lines.is_empty() {
                lines.push("\n**明日盯盘清单**".into());
                for w in watchlist_lines {
                    lines.push(format!("- {w}"));
                }
            }
            if !redline_alerts.is_empty() {
                lines.push("\n**异动红线警示**".into());
                for r in redline_alerts {
                    lines.push(format!("- {r}"));
                }
            }
            if !emerging_clues.is_empty() {
                lines.push("\n**暗线萌芽（探索性线索，非确认主线）**".into());
                for c in emerging_clues {
                    lines.push(format!("- {c}"));
                }
            }
            lines.push("\n> 以上为盘后客观数据统计与风控纪律提示，不构成任何买卖建议。".into());
            (title, lines.join("\n"))
        }
        NotificationEvent::HighAuthorityCatalyst {
            authority_tier,
            published_at_shanghai,
            title: news_title,
            themes,
            stocks,
            objective_reason,
            ..
        } => {
            let title = format!("权威催化提醒 · {authority_tier}");
            let mut lines = vec![
                format!("**发布时间**：{published_at_shanghai}"),
                format!("**新闻标题**：{news_title}"),
            ];
            if !themes.is_empty() {
                lines.push(format!("**关联题材**：{}", themes.join("、")));
            }
            if !stocks.is_empty() {
                lines.push(format!("**关联标的**：{}", stocks.join("、")));
            }
            if !objective_reason.is_empty() {
                lines.push(format!("**客观归因**：{objective_reason}"));
            }
            (title, lines.join("\n"))
        }
        NotificationEvent::AnomalyRedlineAlert {
            report_date,
            security_id,
            security_name,
            streak_days,
            anomaly_status,
            dev_10d,
            dev_30d,
            next_day_headroom,
            primary_theme,
        } => {
            let st_cn = match anomaly_status.as_str() {
                "triggered" | "redline" => "已触发严重异动",
                _ => "临近严重异动红线",
            };
            let title = format!("异动红线预警 · {security_name}({security_id})");
            let d10 = dev_10d
                .map(|v| format!("{:+.1}%", v * 100.0))
                .unwrap_or_else(|| "—".into());
            let d30 = dev_30d
                .map(|v| format!("{:+.1}%", v * 100.0))
                .unwrap_or_else(|| "—".into());
            let head = next_day_headroom
                .map(|v| format!("{:+.1}%", v * 100.0))
                .unwrap_or_else(|| "—".into());
            let theme = primary_theme.as_deref().unwrap_or("独立催化");
            let body = format!(
                "**交易日**：{report_date}\n**标的**：{security_id} {security_name}（{streak_days}连板）\n**状态**：{st_cn}\n**偏离度**：10日 {d10} / 30日 {d30}\n**明日安全空间**：{head}\n**主驱题材**：{theme}"
            );
            (title, body)
        }
    }
}

/// Format Feishu interactive lark_md card JSON payload (RFC-0010 §5.1).
pub fn format_feishu_card(
    event: &NotificationEvent,
    timestamp_secs: i64,
    secret: Option<&str>,
) -> serde_json::Value {
    let (title, raw_body) = render_event_markdown(event);
    let body: String = raw_body.chars().take(FEISHU_CARD_MAX_CHARS).collect();
    let template = match event {
        NotificationEvent::DailyBriefReady { .. } => "blue",
        NotificationEvent::HighAuthorityCatalyst { .. } => "orange",
        NotificationEvent::AnomalyRedlineAlert { .. } => "red",
    };
    let mut payload = serde_json::json!({
        "msg_type": "interactive",
        "card": {
            "header": {
                "title": { "tag": "plain_text", "content": title },
                "template": template
            },
            "elements": [
                {
                    "tag": "markdown",
                    "content": body
                }
            ]
        }
    });
    if let Some(sec) = secret.map(str::trim).filter(|s| !s.is_empty())
        && let Some(obj) = payload.as_object_mut()
    {
        obj.insert(
            "timestamp".into(),
            serde_json::json!(timestamp_secs.to_string()),
        );
        obj.insert(
            "sign".into(),
            serde_json::json!(feishu_hmac_sign(timestamp_secs, sec)),
        );
    }
    payload
}

/// Format WeCom Markdown JSON payload strictly truncated to `<= 4000` UTF-8 bytes (RFC-0010 §5.2).
pub fn format_wecom_markdown(event: &NotificationEvent) -> serde_json::Value {
    let (title, body) = render_event_markdown(event);
    let combined = format!("### {title}\n{body}");
    let safe = truncate_utf8_bytes(&combined, WECOM_MARKDOWN_MAX_BYTES);
    serde_json::json!({
        "msgtype": "markdown",
        "markdown": {
            "content": safe
        }
    })
}
