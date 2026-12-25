//! Context budget for a local model. Pure arithmetic, no network.
//!
//! Tokens are estimated as bytes / 3, which over-counts English (about 4 bytes a token) so the
//! estimate errs on the side of a window that is too small, not too big.

pub const BYTES_PER_TOKEN: usize = 3;

/// Limit assumed when the model does not report one (the llama3 default).
pub const FALLBACK_LIMIT: usize = 8192;

/// Smallest `num_ctx` ever sent.
const MIN_CTX: usize = 512;

pub fn estimate_tokens(bytes: usize) -> usize {
    bytes.div_ceil(BYTES_PER_TOKEN)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContextPlan {
    /// Tokens the call needs: prompt estimate plus the reply allowance.
    pub need: usize,
    /// `num_ctx` to send: the need plus headroom, up to the model's limit.
    pub num_ctx: usize,
    pub fits: bool,
}

/// The estimate can be a little low (digits and many languages take more tokens than bytes / 3
/// suggests), so `num_ctx` is a quarter larger than the need, up to the model's limit.
fn with_headroom(need: usize) -> usize {
    need + need / 4 + 256
}

pub fn plan(prompt_bytes: usize, num_predict: usize, model_limit: usize) -> ContextPlan {
    let need = estimate_tokens(prompt_bytes) + num_predict;
    ContextPlan {
        need,
        num_ctx: with_headroom(need).min(model_limit).max(MIN_CTX.min(model_limit)),
        fits: need <= model_limit,
    }
}

/// The plan when the model's limit is not known: nothing is refused here, and `num_ctx` follows
/// the need. The reply check in `ollama.rs` catches a prompt that did not fit.
pub fn plan_unknown(prompt_bytes: usize, num_predict: usize) -> ContextPlan {
    let need = estimate_tokens(prompt_bytes) + num_predict;
    ContextPlan { need, num_ctx: with_headroom(need).max(MIN_CTX), fits: true }
}

/// Bytes of contract text one window may carry, after the fixed prompt and the reply allowance.
pub fn text_budget_bytes(model_limit: usize, num_predict: usize, scaffold_bytes: usize) -> usize {
    let fixed = estimate_tokens(scaffold_bytes) + num_predict;
    model_limit.saturating_sub(fixed) * BYTES_PER_TOKEN
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimate_is_bytes_over_three_rounded_up() {
        assert_eq!(estimate_tokens(0), 0);
        assert_eq!(estimate_tokens(1), 1);
        assert_eq!(estimate_tokens(3), 1);
        assert_eq!(estimate_tokens(4), 2);
        assert_eq!(estimate_tokens(9000), 3000);
    }

    #[test]
    fn num_ctx_is_the_need_with_headroom_up_to_the_limit() {
        let p = plan(6000, 4096, 32768);
        assert_eq!(p.need, 2000 + 4096);
        assert_eq!(p.num_ctx, 6096 + 1524 + 256, "headroom over the need");
        assert!(p.fits);
        let p = plan(30000, 4096, 8192);
        assert_eq!(p.num_ctx, 8192);
        assert!(!p.fits);
    }

    #[test]
    fn a_tiny_prompt_still_gets_a_sane_context() {
        let p = plan(10, 100, 8192);
        assert_eq!(p.num_ctx, 512);
        assert!(p.fits);
    }

    #[test]
    fn text_budget_leaves_room_for_prompt_and_reply() {
        // 8192 limit, 4096 reply, 3000 byte scaffold: 8192 - 1000 - 4096 = 3096 tokens.
        assert_eq!(text_budget_bytes(8192, 4096, 3000), 3096 * 3);
        assert_eq!(text_budget_bytes(2000, 4096, 3000), 0);
    }
}
