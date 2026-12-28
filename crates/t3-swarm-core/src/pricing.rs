#[derive(Debug, Clone, Copy)]
pub struct ModelPricing {
    /// USD per 1M fresh input tokens
    pub input_per_m: f64,
    /// USD per 1M cached read tokens
    pub cache_read_per_m: f64,
    /// USD per 1M cache creation/write tokens
    pub cache_write_per_m: f64,
    /// USD per 1M output tokens (including reasoning tokens when billed as output)
    pub output_per_m: f64,
}

pub fn lookup_pricing(provider: Option<&str>, model: Option<&str>) -> ModelPricing {
    let m = model.unwrap_or("").to_ascii_lowercase();
    let p = provider.unwrap_or("").to_ascii_lowercase();

    if m.contains("opus") {
        ModelPricing { input_per_m: 15.0, cache_read_per_m: 1.50, cache_write_per_m: 18.75, output_per_m: 75.0 }
    } else if m.contains("sonnet") || p.contains("claude") {
        ModelPricing { input_per_m: 3.0, cache_read_per_m: 0.30, cache_write_per_m: 3.75, output_per_m: 15.0 }
    } else if m.contains("haiku") {
        ModelPricing { input_per_m: 0.80, cache_read_per_m: 0.08, cache_write_per_m: 1.00, output_per_m: 4.0 }
    } else if m.contains("o4-mini") || m.contains("mini") {
        ModelPricing { input_per_m: 1.10, cache_read_per_m: 0.275, cache_write_per_m: 1.10, output_per_m: 4.40 }
    } else if m.contains("o3") {
        ModelPricing { input_per_m: 2.0, cache_read_per_m: 0.50, cache_write_per_m: 2.0, output_per_m: 8.0 }
    } else if m.contains("gpt-4.1") {
        ModelPricing { input_per_m: 2.0, cache_read_per_m: 0.50, cache_write_per_m: 2.0, output_per_m: 8.0 }
    } else if m.contains("gpt-5") || m.contains("codex") || p.contains("openai") || p.contains("codex") {
        ModelPricing { input_per_m: 1.50, cache_read_per_m: 0.15, cache_write_per_m: 1.50, output_per_m: 10.0 }
    } else if m.contains("flash") || m.contains("helium") || m.contains("hydrogen") {
        ModelPricing { input_per_m: 0.30, cache_read_per_m: 0.075, cache_write_per_m: 0.30, output_per_m: 2.50 }
    } else if m.contains("gemini") || m.contains("neon") || m.contains("carbon") || p.contains("antigravity") || p.contains("google") {
        ModelPricing { input_per_m: 1.25, cache_read_per_m: 0.31, cache_write_per_m: 1.25, output_per_m: 10.0 }
    } else {
        ModelPricing { input_per_m: 2.0, cache_read_per_m: 0.20, cache_write_per_m: 2.50, output_per_m: 10.0 }
    }
}

pub fn calculate_cost_usd(
    provider: Option<&str>,
    model: Option<&str>,
    input_tokens: i64,
    cache_read_tokens: i64,
    cache_write_tokens: i64,
    output_tokens: i64,
) -> f64 {
    let r = lookup_pricing(provider, model);
    let cost = (input_tokens.max(0) as f64 / 1_000_000.0) * r.input_per_m
        + (cache_read_tokens.max(0) as f64 / 1_000_000.0) * r.cache_read_per_m
        + (cache_write_tokens.max(0) as f64 / 1_000_000.0) * r.cache_write_per_m
        + (output_tokens.max(0) as f64 / 1_000_000.0) * r.output_per_m;
    (cost * 1_000_000.0).round() / 1_000_000.0
}

/// Cache hit percentage in `[0.0, 100.0]`.
pub fn cache_hit_pct(input_tokens: i64, cache_read_tokens: i64, cache_write_tokens: i64) -> f64 {
    let denom = input_tokens.max(0) + cache_read_tokens.max(0) + cache_write_tokens.max(0);
    if denom == 0 {
        return 0.0;
    }
    let pct = (cache_read_tokens.max(0) as f64 * 100.0) / denom as f64;
    (pct * 10.0).round() / 10.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_cost_and_cache_hit_ratio() {
        let cost = calculate_cost_usd(Some("anthropic"), Some("claude-sonnet-4"), 100_000, 900_000, 0, 10_000);
        // 0.30 + 0.27 + 0.15 = 0.72
        assert!((cost - 0.72).abs() < 1e-5, "got {cost}");
        assert!((cache_hit_pct(100_000, 900_000, 0) - 90.0).abs() < 0.01);
        assert_eq!(cache_hit_pct(0, 0, 0), 0.0);
    }
}
