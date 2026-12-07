//! Fast-tier search: dispatch, budgets, telemetry, and the honest degradation
//! vocabulary.
//!
//! The orchestrator owns every decision an adapter is not allowed to make: which
//! engines run, how long each gets, what a failure means for the pool, and what
//! the caller is told about it. Adapters only answer "here are results" or "here
//! is why I could not".
//!
//! # The three budgets
//!
//! - **per-engine abort** — bounds one adapter.
//! - **pool soft deadline** — engines still in flight are recorded and abandoned;
//!   their requests keep running. This is what stops one straggler from defining
//!   the latency of every search.
//! - **chronic budget** — a tighter abort for engines whose breaker has tripped
//!   repeatedly, so a permanently broken engine cannot cost the full budget on
//!   every call.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ferret_config::Config;
use ferret_core::search::{
    EnginePool, EngineTelemetry, EngineWarning, QueryUnderstanding, SearchOutput, SearchResultItem,
};
use ferret_core::vector::cosine;
use ferret_core::{
    EngineOutcome as WireOutcome, EngineWarningCode, SearchDepth, SearchStatus, SearchStatusReason,
    Vertical,
};
use ferret_embed::EmbeddingClient;
use tokio::task::JoinSet;

use crate::engine::{
    Engine, EngineEntry, EngineFailure, EngineOutcome, EngineQuery, FailureReason, Shared,
    SkipReason, Transport,
};
use crate::fanout;
use crate::filters::ResultFilters;
use crate::fusion::{self, EngineList};
use crate::intent;
use crate::ledger::Ledger;
use crate::off_query;
use crate::rerank::{RerankClient, Scored};
use crate::verticals;

/// Consecutive failures after which an engine gets the tighter chronic budget.
const CHRONIC_THRESHOLD: u32 = 3;

/// What a caller asks for.
#[derive(Debug, Clone)]
pub struct SearchRequest {
    /// The display query: the inputs joined by ` | ` when there are several, which is
    /// what the response echoes and what the cache is keyed on.
    pub query: String,
    /// What to dispatch. One entry for a single-query call; the normalised list for an
    /// array call. `query` is derived from this, never the other way round.
    pub queries: Vec<String>,
    pub max_results: usize,
    /// Caller's vertical; wins over classification.
    pub vertical: Option<Vertical>,
    pub language: Option<String>,
    pub country: Option<String>,
    /// Restrict dispatch to these engine names.
    pub engines: Option<Vec<String>>,
    /// Ignore any stored answer and ask the engines again, then replace it.
    pub force_refresh: bool,
    /// Resolved from the query by the classifier unless the caller set it.
    pub from_date: Option<String>,
    pub to_date: Option<String>,
    /// Hosts to keep. Empty means every host is eligible.
    pub include_domains: Vec<String>,
    /// Hosts to drop. An exclude wins over an include.
    pub exclude_domains: Vec<String>,
    /// Require the query's phrase in each result's title or snippet.
    pub exact_match: bool,
    /// How much work this call may do. Fast and ultra-fast never read result pages.
    pub depth: SearchDepth,
}

impl SearchRequest {
    pub fn new(query: impl Into<String>) -> Self {
        Self {
            query: query.into(),
            queries: Vec::new(),
            max_results: 10,
            vertical: None,
            language: None,
            country: None,
            engines: None,
            force_refresh: false,
            from_date: None,
            to_date: None,
            include_domains: Vec::new(),
            exclude_domains: Vec::new(),
            exact_match: false,
            depth: SearchDepth::Balanced,
        }
    }

    /// The post-fusion narrows this request asks for.
    pub fn filters(&self) -> ResultFilters {
        ResultFilters {
            include_domains: self.include_domains.clone(),
            exclude_domains: self.exclude_domains.clone(),
            exact_match: self.exact_match,
            from_date: self.from_date.clone(),
            to_date: self.to_date.clone(),
        }
    }

    /// A call over several phrasings. The display query is derived here so the two
    /// cannot disagree.
    pub fn over(queries: Vec<String>) -> Self {
        let display = crate::fanout::display_query(&queries);
        Self {
            queries,
            ..Self::new(display)
        }
    }

    /// The queries to dispatch, defaulting to the single display query.
    pub fn dispatch_queries(&self) -> Vec<String> {
        if self.queries.is_empty() {
            vec![self.query.clone()]
        } else {
            self.queries.clone()
        }
    }
}

/// The search service: a fixed engine roster, a ledger, and the configured budgets.
pub struct SearchService {
    /// Every adapter this service can dispatch, by name.
    adapters: Vec<(&'static str, Arc<dyn Engine>)>,
    /// True when engines are chosen from a vertical's pool. False for a service built
    /// from an explicit roster (tests, and any caller that wants exactly these engines),
    /// where every entry is available in every vertical.
    pooled: bool,
    ledger: Ledger,
    /// The answer cache, when it is enabled and open. `None` means every search
    /// dispatches, which is a working configuration rather than a failure.
    store: Option<ferret_store::Store>,
    engine_timeout: Duration,
    pool_soft_deadline: Duration,
    chronic_deadline: Duration,
    /// Whether a credential is configured, which decides whether its engine exists at all.
    has_brave_key: bool,
    has_github_token: bool,
    /// An opt-in reranking service. `None` is the keyless default: fusion order is the answer.
    reranker: Option<Arc<RerankClient>>,
    /// Results below this rerank score are dropped. `0` keeps all.
    relevance_threshold: f64,
    /// The opt-in embedding service, used only by the context component.
    embedder: Option<Arc<EmbeddingClient>>,
    /// Whether a search re-scores its fused list by semantic closeness to the query.
    context_rank: bool,
}

impl std::fmt::Debug for SearchService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SearchService")
            .field("engines", &self.engine_names())
            .field("engine_timeout_ms", &self.engine_timeout.as_millis())
            .field(
                "pool_soft_deadline_ms",
                &self.pool_soft_deadline.as_millis(),
            )
            .finish()
    }
}

impl SearchService {
    /// A service over an explicit roster: every engine runs for every vertical.
    pub fn new(entries: impl IntoIterator<Item = EngineEntry>, cfg: &Config) -> Self {
        Self::build(
            entries.into_iter().map(|e| (e.name(), e.engine)).collect(),
            false,
            cfg,
        )
    }

    /// A service that dispatches each vertical's own pool.
    pub fn from_pools(adapters: Vec<(&'static str, Arc<dyn Engine>)>, cfg: &Config) -> Self {
        Self::build(adapters, true, cfg)
    }

    fn build(adapters: Vec<(&'static str, Arc<dyn Engine>)>, pooled: bool, cfg: &Config) -> Self {
        Self {
            adapters,
            pooled,
            ledger: Ledger::new(&cfg.data_dir, cfg.rest_base_ms),
            store: if cfg.cache_enabled {
                match ferret_store::Store::open_with(
                    &cfg.cache_path(),
                    ferret_store::Ttl {
                        content_seconds: cfg.cache_ttl_content,
                        search_seconds: cfg.cache_ttl_search,
                    },
                ) {
                    Ok(store) => Some(store),
                    Err(e) => {
                        tracing::warn!(error = %e, "cache unavailable; searches will not be cached");
                        None
                    }
                }
            } else {
                None
            },
            has_brave_key: cfg.brave_api_key.is_some(),
            has_github_token: cfg.github_token.is_some(),
            engine_timeout: Duration::from_millis(cfg.engine_timeout_ms),
            pool_soft_deadline: Duration::from_millis(cfg.pool_soft_deadline_ms),
            chronic_deadline: Duration::from_millis(cfg.chronic_deadline_ms),
            reranker: RerankClient::from_config(cfg).map(Arc::new),
            relevance_threshold: cfg.relevance_threshold,
            embedder: EmbeddingClient::from_config(cfg).map(Arc::new),
            context_rank: cfg.context_rank,
        }
    }

    /// Re-score the fused list by semantic closeness to the query, when configured.
    ///
    /// Off unless `FERRET_CONTEXT_RANK` is on: it costs one embedding per result plus one for the
    /// query, which a keyword install must not pay on every search. The multiplier is the
    /// reference's `[0.8, 1.2]` band, so a semantic near-match can move a result two places but
    /// cannot make a lexically empty page win.
    ///
    /// A failure returns a warning and leaves every score alone. That is the same rule the reranker
    /// follows: a degraded ordering the caller can see is better than a silently different one.
    async fn apply_context_rank(&self, query: &str, fused: &mut [fusion::Fused]) -> Option<String> {
        if !self.context_rank || fused.is_empty() {
            return None;
        }
        let Some(embedder) = self.embedder.as_ref() else {
            return Some(
                "context ranking is enabled but no embedding service is configured; scores kept"
                    .to_string(),
            );
        };
        let mut inputs = Vec::with_capacity(fused.len() + 1);
        inputs.push(query.to_string());
        inputs.extend(
            fused
                .iter()
                .map(|item| format!("{}\n{}", item.item.title, item.item.snippet)),
        );
        let vectors = match embedder.embed(&inputs).await {
            Ok(vectors) if vectors.len() == inputs.len() => vectors,
            Ok(vectors) => {
                tracing::warn!(
                    expected = inputs.len(),
                    got = vectors.len(),
                    "context ranking got the wrong number of vectors; scores kept"
                );
                return Some("context ranking unavailable; scores kept".to_string());
            }
            Err(error) => {
                tracing::warn!(error = %error, "context ranking failed; scores kept");
                return Some(format!(
                    "context ranking unavailable; scores kept ({error})"
                ));
            }
        };
        let query_vector = &vectors[0];
        for (item, vector) in fused.iter_mut().zip(vectors.iter().skip(1)) {
            let cos = cosine(query_vector, vector).clamp(-1.0, 1.0);
            // A negative cosine is not a closeness signal, so the reported component floors at
            // zero while the multiplier still uses the full range.
            item.item.evidence_score.components.context_cosine = cos.max(0.0);
            let multiplier = 0.8 + 0.4 * (cos + 1.0) / 2.0;
            item.item.relevance_score = (item.item.relevance_score * multiplier).clamp(0.0, 1.0);
            item.item.evidence_score.r#final =
                (item.item.evidence_score.r#final * multiplier).clamp(0.0, 1.0);
            item.item.evidence_score.explanation =
                format!("{} ctx={cos:.3}", item.item.evidence_score.explanation);
        }
        fused.sort_by(|a, b| {
            b.item
                .relevance_score
                .partial_cmp(&a.item.relevance_score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        None
    }

    pub fn engine_names(&self) -> Vec<&'static str> {
        self.adapters.iter().map(|(name, _)| *name).collect()
    }

    /// The pool a vertical dispatches, as entries the pool machinery understands.
    fn pool_for(&self, vertical: Vertical) -> Vec<Arc<EngineEntry>> {
        if !self.pooled {
            return self
                .adapters
                .iter()
                .map(|(_, engine)| Arc::new(EngineEntry::new(Shared(Arc::clone(engine)))))
                .collect();
        }
        // The plain pool, then whatever credentials the caller configured. An engine whose
        // key is absent is not in the pool at all — the reference builds its pools this
        // way, and a keyless install has no Brave there either.
        let keyed = verticals::keyed_for(vertical, |key| match key {
            verticals::Key::Brave => self.has_brave_key,
            verticals::Key::GitHub => self.has_github_token,
        });
        verticals::pool(vertical)
            .iter()
            .copied()
            .chain(keyed)
            .filter_map(|pool_entry| {
                let engine = self
                    .adapters
                    .iter()
                    .find(|(name, _)| *name == pool_entry.name)
                    .map(|(_, engine)| Arc::clone(engine))?;
                Some(Arc::new(
                    EngineEntry::new(Shared(engine))
                        .with_weight(pool_entry.weight)
                        .with_quality(pool_entry.quality)
                        .with_secondary(pool_entry.secondary)
                        .with_opt_in(pool_entry.opt_in),
                ))
            })
            .collect()
    }

    pub fn ledger(&self) -> &Ledger {
        &self.ledger
    }

    /// Run one search end to end.
    pub async fn search(&self, request: SearchRequest) -> SearchOutput {
        // A caller who set `from`/`to` has bounded the result set by date, which routes to the news
        // pool even when the query text says nothing about time.
        let date_bound = request.from_date.is_some() || request.to_date.is_some();
        let vertical = intent::resolve(&request.query, date_bound, request.vertical);

        let filters = request.filters();

        // A cache-only tier answers from the store or says it missed. It never dispatches,
        // which is the whole difference between it and `fast`.
        if request.depth == SearchDepth::UltraFast {
            if let Some(store) = self.store.as_ref().filter(|_| !request.force_refresh) {
                match store.get_search(&request.query) {
                    Ok(Some(answer)) => {
                        tracing::debug!(query = %request.query, "served from the answer cache");
                        return replay(answer, &request, &filters);
                    }
                    Ok(None) => {}
                    Err(e) => tracing::warn!(error = %e, "answer cache lookup failed"),
                }
            }
            return cache_miss(&request, vertical);
        }

        // A stored answer, if there is one. Deliberately before engine selection:
        // a cache hit must not depend on which engines are configured today, and
        // must not pay for a warm-up to answer a question asked yesterday.
        //
        // A narrowed request skips the answer cache: the key is the query alone, so a
        // filtered answer would be another question's results. The cache itself only ever
        // holds unfiltered answers, which is what makes the replay path filter correctly.
        if filters.is_empty()
            && let Some(store) = self.store.as_ref().filter(|_| !request.force_refresh)
        {
            match store.get_search(&request.query) {
                Ok(Some(answer)) => {
                    tracing::debug!(query = %request.query, "served from the answer cache");
                    return replay(answer, &request, &filters);
                }
                Ok(None) => {}
                Err(e) => tracing::warn!(error = %e, "answer cache lookup failed"),
            }
        }

        let roster = self.select_engines(&request, vertical);

        // Prepare every engine's transport FIRST, and start the clock after. A
        // session's warm-up visits are the cost of having an identity at all, not the
        // cost of answering this query; charging them to the pool's soft deadline made
        // the first search of a process pay for two origin visits plus the request and
        // get abandoned half the time. Measured: with preparation inside the budget the
        // port reported zero results and `some_engines_failed` where the reference
        // reported ten results, on the same query in the same minute.
        //
        // Concurrent because they are independent, and each engine is prepared once per
        // process regardless of how many queries follow.
        futures_util::future::join_all(roster.iter().map(|e| e.engine.prepare())).await;

        // What to ask. The caller's queries, plus — for a single-query call only — up to
        // two variants. An array caller already supplied their own variants, and adding
        // more would multiply the load they deliberately bounded.
        let user_queries = request.dispatch_queries();
        let mut variants: Vec<String> = Vec::new();
        if user_queries.len() == 1 {
            for variant in fanout::auto_variants(&user_queries[0], vertical) {
                if !user_queries
                    .iter()
                    .any(|q| q.trim().eq_ignore_ascii_case(variant.trim()))
                {
                    variants.push(variant);
                }
            }
        }
        let mut dispatch_queries = user_queries.clone();
        dispatch_queries.extend(variants.iter().cloned());

        let started = Instant::now();
        // Concurrent: the variants exist to add recall without adding wall time, and the
        // queries in an array call are independent hedges.
        let dispatched = futures_util::future::join_all(
            dispatch_queries
                .iter()
                .map(|query| self.dispatch(&request, &roster, query)),
        )
        .await;
        let elapsed_ms = started.elapsed().as_millis() as u64;

        // Every dispatch keeps its outcomes: a dispatch where every engine was resting
        // still has telemetry to report (the skip reason is the answer to "why nothing
        // happened"). It is excluded from `queries_executed` only, because no engine was
        // reached for it — the reference's `reachedAnEngine` rule.
        let reached: Vec<(String, Vec<EngineOutcome>)> =
            dispatch_queries.into_iter().zip(dispatched).collect();
        let executed: Vec<String> = reached
            .iter()
            .filter(|(_, outcomes)| outcomes.iter().any(|o| o.skipped.is_none()))
            .map(|(q, _)| q.clone())
            .collect();

        let narrowed = !filters.is_empty();
        let output = self
            .assemble(
                request, vertical, reached, executed, variants, elapsed_ms, &roster, &filters,
            )
            .await;
        // A filtered answer is not stored: the cache key is the query alone, and a later
        // unfiltered call would replay this subset as if it were the whole answer.
        if !narrowed {
            self.store_answer(&output);
        }
        output
    }

    /// Store a fresh answer, results and verdict and all.
    ///
    /// The verdict is not stored — see `ferret_store::search` for why — so a replay
    /// recomputes its status from the results it serves, exactly as the reference does.
    fn store_answer(&self, output: &SearchOutput) {
        let Some(store) = &self.store else {
            return;
        };
        let Ok(results) = serde_json::to_string(&output.results) else {
            return;
        };
        let engines = serde_json::to_string(&output.engines_used).unwrap_or_else(|_| "[]".into());
        // Nothing is stored when nothing was found: a miss today should be a real
        // search tomorrow, and a cached empty set would hold a transient block for a
        // day. The reference stores it anyway; this is a deliberate difference and it
        // is recorded in the change's divergences note.
        if output.results.is_empty() {
            return;
        }
        let entry = ferret_store::NewAnswer {
            query: output.query.clone(),
            results,
            engines_used: engines,
        };
        if let Err(e) = store.put_search(&entry) {
            tracing::warn!(error = %e, "could not cache the answer");
        }
    }

    /// Which engines this request may use.
    ///
    /// A caller-named set wins; otherwise every non-opt-in engine is eligible.
    /// Unknown names are ignored rather than fatal so a stale config does not make
    /// search impossible.
    fn select_engines(&self, request: &SearchRequest, vertical: Vertical) -> Vec<Arc<EngineEntry>> {
        let pool = self.pool_for(vertical);
        match &request.engines {
            Some(names) if !names.is_empty() => pool
                .into_iter()
                .filter(|e| names.iter().any(|n| n.eq_ignore_ascii_case(e.name())))
                .collect(),
            // An opt-in engine is only ever dispatched when named: the reference measured
            // its three long-tail indexes as unreliable by default, and a default query
            // paying for three challenge pages is a slower answer with nothing in it.
            _ => pool.into_iter().filter(|e| !e.opt_in).collect(),
        }
    }

    /// Dispatch every eligible engine under the three budgets.
    async fn dispatch(
        &self,
        request: &SearchRequest,
        roster: &[Arc<EngineEntry>],
        query_text: &str,
    ) -> Vec<EngineOutcome> {
        let mut outcomes: Vec<EngineOutcome> = Vec::new();
        let mut set: JoinSet<(usize, EngineOutcome)> = JoinSet::new();
        // Engines spawned but not yet reported, so an abandoned one can still be
        // recorded instead of silently vanishing from telemetry.
        let mut pending: BTreeMap<usize, &'static str> = BTreeMap::new();
        let mut slot = 0usize;

        for entry in roster {
            let name = entry.name();

            if let Some((reason, remaining)) = self.ledger.rest_status(name) {
                outcomes.push(EngineOutcome::skipped(
                    name,
                    SkipReason {
                        reason,
                        cooldown_remaining_ms: remaining,
                    },
                ));
                continue;
            }

            let chronic = self.ledger.read(name).consecutive_failures >= CHRONIC_THRESHOLD;
            let budget = if chronic {
                self.chronic_deadline.min(self.engine_timeout)
            } else {
                self.engine_timeout
            };

            let engine = Arc::clone(&entry.engine);
            let query = EngineQuery {
                query: query_text.to_string(),
                max_results: request.max_results,
                language: request.language.clone(),
                country: request.country.clone(),
                // The date bound comes from the query's own words, resolved once by the
                // classifier, so every engine in the pool filters on the same range.
                from_date: request.from_date.clone(),
                to_date: request.to_date.clone(),
            };
            let id = slot;
            slot += 1;
            pending.insert(id, name);

            set.spawn(async move {
                let started = Instant::now();
                let result = tokio::time::timeout(budget, engine.search(&query)).await;
                let latency_ms = started.elapsed().as_millis() as u64;
                let outcome = match result {
                    Err(_) => EngineOutcome::failed(
                        engine.name(),
                        EngineFailure::Timeout(format!(
                            "engine did not answer within {}ms",
                            budget.as_millis()
                        )),
                        latency_ms,
                    ),
                    Ok(Ok(results)) => EngineOutcome::ok(engine.name(), results, latency_ms),
                    Ok(Err(failure)) => EngineOutcome::failed(engine.name(), failure, latency_ms),
                };
                (id, outcome)
            });
        }

        let deadline = Instant::now() + self.pool_soft_deadline;
        loop {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let remaining = deadline - now;
            match tokio::time::timeout(remaining, set.join_next()).await {
                Err(_) => break,
                Ok(None) => break,
                Ok(Some(Ok((id, outcome)))) => {
                    pending.remove(&id);
                    outcomes.push(outcome);
                }
                Ok(Some(Err(join_err))) => {
                    // A panicking adapter must not take the search down. Its engine
                    // name is unknown here, so the failure is recorded generically.
                    outcomes.push(EngineOutcome::failed(
                        "unknown",
                        EngineFailure::Error(format!("engine task failed: {join_err}")),
                        self.pool_soft_deadline.as_millis() as u64,
                    ));
                }
            }
        }

        if !set.is_empty() {
            // Abandoned at the pool deadline. The tasks are detached rather than
            // aborted: their requests keep running and may still warm a cache in a
            // later change, exactly as the reference behaves.
            set.detach_all();
            for (_id, name) in pending {
                outcomes.push(EngineOutcome {
                    engine: name.to_string(),
                    results: Vec::new(),
                    failure: None,
                    latency_ms: self.pool_soft_deadline.as_millis() as u64,
                    skipped: None,
                    timed_out: true,
                    off_query: false,
                    transport: Transport::default(),
                });
            }
        }

        outcomes
    }

    /// Turn outcomes into the wire payload.
    /// Turn per-query outcomes into the wire payload.
    ///
    /// The multi-dispatch aggregation is the reference's, rule for rule: telemetry is
    /// keyed by engine and its latency and result counts are **summed**, an error in any
    /// dispatch marks the engine errored, and `dedup_kept` is counted against the final
    /// fused set. `engines_used` is then derived from `dedup_kept > 0` — "who ended up in
    /// the answer" — because an engine that fired and contributed nothing should not be
    /// listed as a source.
    #[allow(clippy::too_many_arguments)]
    async fn assemble(
        &self,
        request: SearchRequest,
        vertical: Vertical,
        reached: Vec<(String, Vec<EngineOutcome>)>,
        executed: Vec<String>,
        rewrites: Vec<String>,
        elapsed_ms: u64,
        roster: &[Arc<EngineEntry>],
        filters: &ResultFilters,
    ) -> SearchOutput {
        // Persist health before anything else: a failure discovered here must hold for
        // the next process, not just this call.
        for (_, outcomes) in &reached {
            for outcome in outcomes {
                if let Some(failure) = &outcome.failure {
                    let retry_after = match failure {
                        EngineFailure::RateLimit { retry_after_ms, .. } => *retry_after_ms,
                        _ => None,
                    };
                    self.ledger
                        .record_failure(&outcome.engine, failure.reason(), retry_after);
                } else if outcome.answered() {
                    self.ledger.record_success(&outcome.engine);
                }
            }
        }

        // Judge each dispatch's answer as a set, then fuse within it. A dispatch is one
        // engine pool's opinion about one query; fusing across queries afterwards keeps
        // each query's opinion at equal weight rather than letting an engine that
        // answered three queries accumulate three contributions.
        let mut per_query: Vec<Vec<EngineOutcome>> = Vec::new();
        let mut lists_per_query: Vec<Vec<fusion::Fused>> = Vec::new();
        let mut any_off_query = false;
        for (query, mut outcomes) in reached {
            judge(&query, &mut outcomes);
            any_off_query |= outcomes.iter().any(|o| o.off_query);
            let lists: Vec<EngineList<'_>> = outcomes
                .iter()
                .filter(|o| !o.results.is_empty())
                .filter_map(|o| {
                    let entry = roster.iter().find(|e| e.name() == o.engine)?;
                    Some(EngineList {
                        engine: entry.name(),
                        weight: entry.effective_weight(),
                        results: &o.results,
                    })
                })
                .collect();
            lists_per_query.push(fusion::fuse(&lists, &query));
            per_query.push(outcomes);
        }

        let mut fused = merge_dispatches(lists_per_query);
        let mut rerank_note: Option<String> = None;
        if let Some(note) = self.apply_context_rank(&request.query, &mut fused).await {
            rerank_note = Some(note);
        }
        if let Some(reranker) = self.reranker.as_ref() {
            let documents: Vec<String> = fused
                .iter()
                .map(|item| format!("{}\n{}", item.item.title, item.item.snippet))
                .collect();
            match reranker
                .rerank(&request.query, &documents, fused.len())
                .await
            {
                Ok(scores) => {
                    let mut slots: Vec<Option<fusion::Fused>> = fused.drain(..).map(Some).collect();
                    let mut ordered = Vec::with_capacity(slots.len());
                    for Scored { index, score } in scores {
                        let Some(mut item) = slots.get_mut(index).and_then(Option::take) else {
                            continue;
                        };
                        let score = score.clamp(0.0, 1.0);
                        item.item.relevance_score = score;
                        item.item.evidence_score.components.cross_encoder = Some(score);
                        item.item.evidence_score.explanation =
                            format!("{} rerank={score:.3}", item.item.evidence_score.explanation);
                        if score < self.relevance_threshold {
                            continue;
                        }
                        ordered.push(item);
                    }
                    ordered.extend(slots.into_iter().flatten());
                    fused = ordered;
                }
                Err(error) => {
                    // A reranker that cannot answer is a degraded ordering, not a failed search:
                    // keep the fusion order and say so, because a caller cannot see the difference
                    // from a model that scored everything equally.
                    tracing::warn!(error = %error, "reranker failed; keeping fusion order");
                    let note = format!("reranker unavailable; fusion order kept ({error})");
                    rerank_note = Some(match rerank_note {
                        Some(existing) => format!("{existing}; {note}"),
                        None => note,
                    });
                }
            }
        }
        // Narrow before telemetry and truncation: the counts a caller reads describe the
        // answer they received. A filter that removes every result is `empty`, not
        // `failed` — the web answered, the narrows did not accept the answer.
        let before_filters = fused.len();
        fused.retain(|f| filters.accepts(&f.item, &request.query));
        let filtered_out = before_filters > 0 && fused.is_empty();
        let kept: BTreeSet<String> = fused.iter().map(|f| f.item.url.clone()).collect();

        // One telemetry row per engine, aggregated across every dispatch it served.
        let mut rows: Vec<EngineTelemetry> = Vec::new();
        for outcomes in &per_query {
            for outcome in outcomes {
                let contribution = self.telemetry_row(outcome, &kept);
                match rows.iter_mut().find(|r| r.name == contribution.name) {
                    Some(existing) => {
                        existing.latency_ms += contribution.latency_ms;
                        existing.result_count += contribution.result_count;
                        existing.dedup_kept += contribution.dedup_kept;
                        if existing.outcome == WireOutcome::Ok
                            && contribution.outcome != WireOutcome::Ok
                        {
                            existing.outcome = contribution.outcome;
                        }
                        if existing.error.is_none() {
                            existing.error = contribution.error;
                        }
                    }
                    None => rows.push(contribution),
                }
            }
        }

        let engines_used: Vec<String> = rows
            .iter()
            .filter(|r| r.dedup_kept > 0)
            .map(|r| r.name.clone())
            .collect();
        let warnings: Vec<EngineWarning> = per_query
            .iter()
            .flat_map(|outcomes| outcomes.iter().filter_map(warning_row))
            .collect();

        let total = rows.len() as u32;
        let healthy = rows.iter().filter(|t| t.result_count > 0).count() as u32;
        let pool_reasons: Vec<String> = if any_off_query {
            vec!["off_query".to_string()]
        } else {
            Vec::new()
        };
        let pool = EnginePool {
            degraded: healthy < total || !pool_reasons.is_empty(),
            healthy,
            reasons: (!pool_reasons.is_empty()).then(|| pool_reasons.clone()),
            total,
        };

        let (status, reason) = if filtered_out {
            (SearchStatus::Empty, Some(SearchStatusReason::NoResults))
        } else {
            compute_status(fused.len(), &rows, &pool_reasons)
        };
        fused.truncate(request.max_results);
        let results: Vec<SearchResultItem> = fused.into_iter().map(|f| f.item).collect();

        // `images[]` is built from the results that carry an asset, which is what makes an
        // image result an image result. Always present for an images-category call: there,
        // the image data is the payload rather than an extra.
        let images: Option<Vec<ferret_core::types::handwritten::ImageItem>> =
            if vertical == Vertical::Images {
                Some(
                    results
                        .iter()
                        .filter_map(|item| {
                            let url = item.image_url.clone()?;
                            Some(ferret_core::types::handwritten::ImageItem {
                                url,
                                alt: item.image_alt.clone(),
                                source_url: item.url.clone(),
                                thumbnail_url: item.thumbnail_url.clone(),
                                width: item.width,
                                height: item.height,
                                engine: None,
                                title: Some(item.title.clone()).filter(|t| !t.is_empty()),
                            })
                        })
                        .collect(),
                )
            } else {
                None
            };

        SearchOutput {
            status,
            reason,
            results,
            query: request.query.clone(),
            engines_used,
            total_time_ms: elapsed_ms,
            response_time_ms: elapsed_ms,
            search_time_ms: elapsed_ms,
            fetch_time_ms: 0,
            query_understanding: QueryUnderstanding {
                intent: vertical,
                entities: Vec::new(),
                date_hint: request.from_date.clone().map(|from| {
                    ferret_core::types::handwritten::DateHint {
                        from_date: Some(from),
                        to_date: request.to_date.clone(),
                    }
                }),
                language: request.language.clone().unwrap_or_else(|| "en".to_string()),
                is_brand_collision_prone: false,
                rewrites,
                compound_terms: fanout::compound_tokens(&request.query),
            },
            queries_executed: executed,
            engine_telemetry: rows,
            engine_warnings: warnings,
            engine_pool: pool,
            evidence: None,
            citations: None,
            images,
            brand_collision_warning: None,
            warning: rerank_note,
        }
    }

    fn telemetry_row(&self, outcome: &EngineOutcome, kept: &BTreeSet<String>) -> EngineTelemetry {
        let (wire_outcome, error) = if let Some(skip) = &outcome.skipped {
            (
                WireOutcome::Skipped,
                Some(format!(
                    "resting after {}: {}ms remaining",
                    skip.reason.as_str(),
                    skip.cooldown_remaining_ms
                )),
            )
        } else if outcome.timed_out {
            (
                WireOutcome::Error,
                Some("soft-deadline timeout: engine abandoned at the pool budget".to_string()),
            )
        } else if let Some(failure) = &outcome.failure {
            (WireOutcome::Error, Some(failure.to_string()))
        } else if outcome.off_query {
            (
                WireOutcome::Error,
                Some("off_query: results shared too little with the query".to_string()),
            )
        } else {
            (WireOutcome::Ok, None)
        };

        EngineTelemetry {
            name: outcome.engine.clone(),
            latency_ms: outcome.latency_ms,
            result_count: outcome.results.len() as u32,
            outcome: wire_outcome,
            dedup_kept: outcome
                .results
                .iter()
                .filter(|r| kept.contains(&r.url))
                .count() as u32,
            error,
        }
    }
}

/// Map an outcome onto a warning row, using the reference's closed code set.
///
/// A challenge maps to `error` because that is what the reference emits for a
/// captcha — the code set has no `challenge` member, and inventing one would be a
/// contract change rather than an improvement.
fn warning_row(outcome: &EngineOutcome) -> Option<EngineWarning> {
    if outcome.skipped.is_some() {
        return None;
    }
    if outcome.timed_out {
        return Some(EngineWarning {
            engine: outcome.engine.clone(),
            code: EngineWarningCode::Timeout,
            message: "soft-deadline timeout: engine did not answer within the pool budget"
                .to_string(),
        });
    }
    if outcome.off_query {
        return Some(EngineWarning {
            engine: outcome.engine.clone(),
            code: EngineWarningCode::OffQuery,
            message: "off_query: results share too little with the query".to_string(),
        });
    }
    let failure = outcome.failure.as_ref()?;
    let code = match failure.reason() {
        FailureReason::RateLimit => EngineWarningCode::Http429,
        FailureReason::Timeout => EngineWarningCode::Timeout,
        FailureReason::Challenge | FailureReason::Error => EngineWarningCode::Error,
    };
    Some(EngineWarning {
        engine: outcome.engine.clone(),
        code,
        message: failure.detail().to_string(),
    })
}

/// Compute `status` / `reason` from the telemetry.
///
/// The distinction that matters: an engine that answered with nothing is healthy,
/// an engine that failed is not. Collapsing them would report a blocked pool as an
/// empty web.
/// The off-query guard, applied to one dispatch.
///
/// The reference's rule is that a set is incoherent only when under a fifth of its
/// results touch the query and none of the first three do. Judging per result discarded
/// ten real Stack Overflow pages about a borrow error because none of them repeated the
/// literal query text, and reported "the engines had nothing" for a question they
/// answered.
fn judge(query: &str, outcomes: &mut [EngineOutcome]) {
    for outcome in outcomes.iter_mut() {
        if outcome.results.is_empty() {
            continue;
        }
        let judges: Vec<off_query::Judge<'_>> = outcome
            .results
            .iter()
            .map(|r| off_query::Judge {
                title: &r.title,
                snippet: &r.snippet,
                url: &r.url,
            })
            .collect();
        if off_query::is_off_query_set(query, &judges) {
            tracing::debug!(
                engine = %outcome.engine,
                results = outcome.results.len(),
                "dropped an engine's answer as off-query"
            );
            outcome.results.clear();
            outcome.off_query = true;
        }
    }
}

/// Reciprocal-rank fusion across dispatches.
///
/// One pass over URL-keyed lists with the same `k = 60` the per-dispatch stage uses, and
/// `relevance_score` renormalised against the best score so the top result is 1.0 in a
/// payload that came from four lists. A single dispatch skips this — re-scoring one list
/// would change the numbers without changing the order.
fn merge_dispatches(lists: Vec<Vec<fusion::Fused>>) -> Vec<fusion::Fused> {
    let non_empty: Vec<Vec<fusion::Fused>> = lists.into_iter().filter(|l| !l.is_empty()).collect();
    if non_empty.len() <= 1 {
        return non_empty.into_iter().next().unwrap_or_default();
    }

    const RRF_K: f64 = 60.0;
    let mut scores: Vec<(String, f64)> = Vec::new();
    let mut best: Vec<(String, usize, fusion::Fused)> = Vec::new();
    for list in &non_empty {
        for (rank, item) in list.iter().enumerate() {
            let contribution = 1.0 / (RRF_K + rank as f64 + 1.0);
            match scores.iter_mut().find(|(url, _)| *url == item.item.url) {
                Some((_, score)) => *score += contribution,
                None => scores.push((item.item.url.clone(), contribution)),
            }
            let better = best
                .iter()
                .find(|(url, _, _)| *url == item.item.url)
                .is_none_or(|(_, best_rank, _)| rank < *best_rank);
            if better {
                best.retain(|(url, _, _)| *url != item.item.url);
                best.push((item.item.url.clone(), rank, item.clone()));
            }
        }
    }

    let max = scores
        .iter()
        .map(|(_, score)| *score)
        .fold(0.0_f64, f64::max);
    let mut merged: Vec<fusion::Fused> = Vec::with_capacity(scores.len());
    for (url, score) in scores {
        let Some(at) = best.iter().position(|(u, _, _)| *u == url) else {
            continue;
        };
        let (_, _, mut item) = best.remove(at);
        item.item.relevance_score = if max > 0.0 { score / max } else { 0.0 };
        merged.push(item);
    }
    merged.sort_by(|a, b| {
        b.item
            .relevance_score
            .partial_cmp(&a.item.relevance_score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    merged
}

fn compute_status(
    result_count: usize,
    telemetry: &[EngineTelemetry],
    pool_reasons: &[String],
) -> (SearchStatus, Option<SearchStatusReason>) {
    let failed = telemetry
        .iter()
        .filter(|t| t.outcome != WireOutcome::Ok)
        .count();

    if result_count > 0 {
        return if failed > 0 {
            (
                SearchStatus::Partial,
                Some(SearchStatusReason::SomeEnginesFailed),
            )
        } else {
            (SearchStatus::Ok, None)
        };
    }

    if failed == 0 {
        return (SearchStatus::Empty, Some(SearchStatusReason::NoResults));
    }
    if pool_reasons.iter().any(|r| r == "off_query") {
        return (SearchStatus::Failed, Some(SearchStatusReason::OffQuery));
    }
    if failed >= telemetry.len() && !telemetry.is_empty() {
        return (
            SearchStatus::Failed,
            Some(SearchStatusReason::AllEnginesFailed),
        );
    }
    (
        SearchStatus::Failed,
        Some(SearchStatusReason::SomeEnginesFailed),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{Engine, EngineFuture, EngineQuery, RawResult};

    #[derive(Debug)]
    pub(super) struct Stub {
        pub(super) name: &'static str,
        pub(super) behaviour: Behaviour,
    }

    #[derive(Debug, Clone)]
    #[allow(clippy::enum_variant_names)]
    pub(super) enum Behaviour {
        Results(usize),
        Fail(EngineFailure),
        Hang,
    }

    impl Engine for Stub {
        fn name(&self) -> &'static str {
            self.name
        }
        fn search<'a>(&'a self, _q: &'a EngineQuery) -> EngineFuture<'a> {
            let behaviour = self.behaviour.clone();
            Box::pin(async move {
                match behaviour {
                    Behaviour::Results(n) => Ok((0..n)
                        .map(|i| RawResult {
                            image_url: None,
                            thumbnail_url: None,
                            width: None,
                            height: None,
                            title: format!("Result {i} on topic"),
                            url: format!("https://example.com/{}/{i}", self.name),
                            snippet: "on topic content".to_string(),
                            published_date: None,
                            rank: i as u32 + 1,
                        })
                        .collect::<Vec<_>>()),
                    Behaviour::Fail(f) => Err(f),
                    Behaviour::Hang => {
                        tokio::time::sleep(Duration::from_secs(3600)).await;
                        Ok(Vec::new())
                    }
                }
            })
        }
    }

    fn cfg() -> Config {
        Config {
            data_dir: std::env::temp_dir().join(format!(
                "ferret-search-test-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            )),
            pool_soft_deadline_ms: 300,
            engine_timeout_ms: 500,
            chronic_deadline_ms: 100,
            // Orchestration tests are about dispatch, not storage: a cache hit would
            // hide the second dispatch they exist to observe. The cache has its own
            // tests below, with its own store.
            cache_enabled: false,
            ..Config::default()
        }
    }

    fn service(stubs: Vec<Stub>) -> SearchService {
        let cfg = cfg();
        SearchService::new(stubs.into_iter().map(EngineEntry::new), &cfg)
    }

    #[tokio::test]
    async fn results_from_every_engine_produce_partial_when_one_failed() {
        let svc = service(vec![
            Stub {
                name: "good",
                behaviour: Behaviour::Results(3),
            },
            Stub {
                name: "bad",
                behaviour: Behaviour::Fail(EngineFailure::Error("500".into())),
            },
        ]);
        let out = svc.search(SearchRequest::new("on topic")).await;

        assert_eq!(out.status, SearchStatus::Partial);
        assert_eq!(out.reason, Some(SearchStatusReason::SomeEnginesFailed));
        assert!(!out.results.is_empty());
        assert_eq!(out.fetch_time_ms, 0, "fast tier must not read pages");
        assert!(out.engine_warnings.iter().any(|w| w.engine == "bad"));
    }

    #[tokio::test]
    async fn every_engine_empty_is_empty_not_failed() {
        let svc = service(vec![
            Stub {
                name: "a",
                behaviour: Behaviour::Results(0),
            },
            Stub {
                name: "b",
                behaviour: Behaviour::Results(0),
            },
        ]);
        let out = svc.search(SearchRequest::new("on topic")).await;

        assert_eq!(out.status, SearchStatus::Empty);
        assert_eq!(out.reason, Some(SearchStatusReason::NoResults));
    }

    #[tokio::test]
    async fn every_engine_failing_is_failed() {
        let svc = service(vec![
            Stub {
                name: "a",
                behaviour: Behaviour::Fail(EngineFailure::Challenge("captcha".into())),
            },
            Stub {
                name: "b",
                behaviour: Behaviour::Fail(EngineFailure::Error("boom".into())),
            },
        ]);
        let out = svc.search(SearchRequest::new("on topic")).await;

        assert_eq!(out.status, SearchStatus::Failed);
        assert_eq!(out.reason, Some(SearchStatusReason::AllEnginesFailed));
        assert!(out.results.is_empty());
    }

    #[tokio::test]
    async fn a_hanging_engine_does_not_hold_the_response() {
        let svc = service(vec![
            Stub {
                name: "fast",
                behaviour: Behaviour::Results(2),
            },
            Stub {
                name: "slow",
                behaviour: Behaviour::Hang,
            },
        ]);
        let started = Instant::now();
        let out = svc.search(SearchRequest::new("on topic")).await;
        let elapsed = started.elapsed();

        assert!(
            elapsed < Duration::from_secs(2),
            "the soft deadline should have returned first, took {elapsed:?}"
        );
        let slow = out
            .engine_telemetry
            .iter()
            .find(|t| t.name == "slow")
            .expect("the abandoned engine must still be reported");
        assert_eq!(slow.outcome, WireOutcome::Error);
        assert!(
            slow.error
                .as_deref()
                .unwrap_or_default()
                .contains("deadline")
        );
    }

    #[tokio::test]
    async fn engines_used_names_only_contributors() {
        let svc = service(vec![
            Stub {
                name: "a",
                behaviour: Behaviour::Results(2),
            },
            Stub {
                name: "b",
                behaviour: Behaviour::Results(0),
            },
        ]);
        let out = svc.search(SearchRequest::new("on topic")).await;
        assert!(out.engines_used.contains(&"a".to_string()));
        assert!(!out.engines_used.contains(&"b".to_string()));
    }

    #[tokio::test]
    async fn a_failed_engine_is_rested_for_the_next_call() {
        let svc = service(vec![
            Stub {
                name: "flaky",
                behaviour: Behaviour::Fail(EngineFailure::RateLimit {
                    detail: "429".into(),
                    retry_after_ms: Some(60_000),
                }),
            },
            Stub {
                name: "ok",
                behaviour: Behaviour::Results(1),
            },
        ]);
        let first = svc.search(SearchRequest::new("on topic")).await;
        assert!(
            first
                .engine_warnings
                .iter()
                .any(|w| w.code == EngineWarningCode::Http429)
        );

        let second = svc.search(SearchRequest::new("on topic")).await;
        let flaky = second
            .engine_telemetry
            .iter()
            .find(|t| t.name == "flaky")
            .unwrap();
        assert_eq!(
            flaky.outcome,
            WireOutcome::Skipped,
            "the rest must survive into the next call"
        );
    }

    #[tokio::test]
    async fn a_caller_named_engine_set_restricts_dispatch() {
        let svc = service(vec![
            Stub {
                name: "a",
                behaviour: Behaviour::Results(1),
            },
            Stub {
                name: "b",
                behaviour: Behaviour::Results(1),
            },
        ]);
        let mut req = SearchRequest::new("on topic");
        req.engines = Some(vec!["b".into()]);
        let out = svc.search(req).await;
        assert_eq!(out.engine_telemetry.len(), 1);
        assert_eq!(out.engine_telemetry[0].name, "b");
    }

    #[tokio::test]
    async fn an_ultra_fast_miss_is_empty_with_a_notice_and_no_dispatch() {
        let svc = service(vec![Stub {
            name: "a",
            behaviour: Behaviour::Results(3),
        }]);
        let mut req = SearchRequest::new("on topic");
        req.depth = SearchDepth::UltraFast;
        let out = svc.search(req).await;

        assert_eq!(out.status, SearchStatus::Empty);
        assert_eq!(out.reason, Some(SearchStatusReason::NoResults));
        assert!(out.results.is_empty());
        assert!(
            out.engine_telemetry.is_empty(),
            "a cache-only tier must not dispatch"
        );
        assert!(
            out.warning
                .as_deref()
                .unwrap_or_default()
                .contains("cache miss")
        );
    }

    #[tokio::test]
    async fn a_domain_filter_narrows_the_answer_and_its_counts() {
        let svc = service(vec![Stub {
            name: "a",
            behaviour: Behaviour::Results(3),
        }]);
        let mut req = SearchRequest::new("on topic");
        req.exclude_domains = vec!["example.com".into()];
        let out = svc.search(req).await;

        assert!(out.results.is_empty());
        assert_eq!(out.status, SearchStatus::Empty);
        assert_eq!(out.reason, Some(SearchStatusReason::NoResults));
        assert!(
            out.engines_used.is_empty(),
            "an engine whose results were all filtered is not a contributor"
        );
        assert_eq!(
            out.engine_telemetry[0].dedup_kept, 0,
            "dedup_kept describes the answer the caller received"
        );
    }

    #[tokio::test]
    async fn a_filter_that_removes_everything_is_empty_even_when_an_engine_failed() {
        let svc = service(vec![
            Stub {
                name: "good",
                behaviour: Behaviour::Results(2),
            },
            Stub {
                name: "bad",
                behaviour: Behaviour::Fail(EngineFailure::Error("500".into())),
            },
        ]);
        let mut req = SearchRequest::new("on topic");
        req.exclude_domains = vec!["example.com".into()];
        let out = svc.search(req).await;

        assert_eq!(out.status, SearchStatus::Empty);
        assert_eq!(out.reason, Some(SearchStatusReason::NoResults));
    }

    #[tokio::test]
    async fn an_exact_phrase_drops_results_that_do_not_quote_it() {
        let svc = service(vec![Stub {
            name: "a",
            behaviour: Behaviour::Results(2),
        }]);
        let mut keep = SearchRequest::new("on topic");
        keep.exact_match = true;
        assert!(
            !svc.search(keep).await.results.is_empty(),
            "the stub titles contain the phrase"
        );

        let mut drop = SearchRequest::new("something absent");
        drop.exact_match = true;
        let out = svc.search(drop).await;
        assert!(out.results.is_empty());
        assert_eq!(out.status, SearchStatus::Empty);
    }

    /// A loopback rerank service with a fixed status and body.
    fn rerank_server(status: u16, body: &'static str) -> std::net::SocketAddr {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut stream = stream;
                let mut buf = [0u8; 16384];
                let _ = stream.read(&mut buf);
                let reason = if status == 200 { "OK" } else { "Error" };
                let response = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
            }
        });
        addr
    }

    fn cfg_with_rerank(addr: std::net::SocketAddr, threshold: f64) -> Config {
        Config {
            rerank_api_base: Some(format!("http://{addr}")),
            relevance_threshold: threshold,
            ..cfg()
        }
    }

    #[tokio::test]
    async fn a_reranker_reorders_and_reports_its_component() {
        let addr = rerank_server(
            200,
            r#"{"results":[{"index":1,"relevance_score":0.9},{"index":0,"relevance_score":0.1}]}"#,
        );
        let cfg = cfg_with_rerank(addr, 0.0);
        let svc = SearchService::new(
            vec![EngineEntry::new(Stub {
                name: "a",
                behaviour: Behaviour::Results(2),
            })],
            &cfg,
        );
        let out = svc.search(SearchRequest::new("on topic")).await;

        assert_eq!(out.results.len(), 2);
        assert!(
            out.results[0].url.ends_with("/1"),
            "the reranker's first place leads: {:?}",
            out.results[0].url
        );
        assert_eq!(out.results[0].relevance_score, 0.9);
        assert_eq!(
            out.results[0].evidence_score.components.cross_encoder,
            Some(0.9)
        );
        assert!(out.warning.is_none());
    }

    #[tokio::test]
    async fn the_threshold_drops_low_scored_results() {
        let addr = rerank_server(
            200,
            r#"{"results":[{"index":1,"relevance_score":0.9},{"index":0,"relevance_score":0.2}]}"#,
        );
        let cfg = cfg_with_rerank(addr, 0.5);
        let svc = SearchService::new(
            vec![EngineEntry::new(Stub {
                name: "a",
                behaviour: Behaviour::Results(2),
            })],
            &cfg,
        );
        let out = svc.search(SearchRequest::new("on topic")).await;
        assert_eq!(out.results.len(), 1);
        assert!(out.results[0].url.ends_with("/1"));
        assert_eq!(out.status, SearchStatus::Ok);
    }

    #[tokio::test]
    async fn a_failing_reranker_keeps_fusion_order_and_says_so() {
        let addr = rerank_server(500, "");
        let cfg = cfg_with_rerank(addr, 0.9);
        let svc = SearchService::new(
            vec![EngineEntry::new(Stub {
                name: "a",
                behaviour: Behaviour::Results(2),
            })],
            &cfg,
        );
        let out = svc.search(SearchRequest::new("on topic")).await;
        assert_eq!(
            out.results.len(),
            2,
            "nothing was dropped by a failed model"
        );
        assert!(
            out.warning
                .as_deref()
                .unwrap_or_default()
                .contains("reranker unavailable"),
            "{:?}",
            out.warning
        );
    }

    fn cfg_with_context(addr: Option<std::net::SocketAddr>) -> Config {
        Config {
            embed_api_base: addr.map(|addr| format!("http://{addr}")),
            embed_model: "test-embed".into(),
            embed_dimensions: 2,
            context_rank: true,
            ..cfg()
        }
    }

    #[tokio::test]
    async fn context_rank_rescores_and_reports_the_component() {
        // One vector for the query, then one per result in fused order.
        let addr = rerank_server(
            200,
            r#"{"data":[{"index":0,"embedding":[1.0,0.0]},{"index":1,"embedding":[1.0,0.0]},{"index":2,"embedding":[0.0,1.0]}]}"#,
        );
        let svc = SearchService::new(
            vec![EngineEntry::new(Stub {
                name: "a",
                behaviour: Behaviour::Results(2),
            })],
            &cfg_with_context(Some(addr)),
        );
        let out = svc.search(SearchRequest::new("on topic")).await;
        assert_eq!(out.results.len(), 2);
        assert!(out.warning.is_none(), "{:?}", out.warning);

        let near = out
            .results
            .iter()
            .find(|r| r.url.ends_with("/0"))
            .expect("first");
        let far = out
            .results
            .iter()
            .find(|r| r.url.ends_with("/1"))
            .expect("second");
        assert!((near.evidence_score.components.context_cosine - 1.0).abs() < 1e-9);
        assert!((far.evidence_score.components.context_cosine - 0.0).abs() < 1e-9);
        assert!(
            near.evidence_score.explanation.contains("ctx="),
            "{}",
            near.evidence_score.explanation
        );
        assert!(
            near.evidence_score.r#final >= far.evidence_score.r#final,
            "the nearer result is not behind"
        );
    }

    #[tokio::test]
    async fn a_failing_context_rank_keeps_scores_and_says_so() {
        let addr = rerank_server(500, "");
        let svc = SearchService::new(
            vec![EngineEntry::new(Stub {
                name: "a",
                behaviour: Behaviour::Results(2),
            })],
            &cfg_with_context(Some(addr)),
        );
        let out = svc.search(SearchRequest::new("on topic")).await;
        assert_eq!(out.results.len(), 2);
        assert!(
            out.warning
                .as_deref()
                .unwrap_or_default()
                .contains("context ranking unavailable"),
            "{:?}",
            out.warning
        );
        assert_eq!(out.results[0].evidence_score.components.context_cosine, 0.0);
        assert!(
            !out.results[0].evidence_score.explanation.contains("ctx="),
            "{}",
            out.results[0].evidence_score.explanation
        );
    }

    #[tokio::test]
    async fn context_rank_without_a_service_says_which_knob_is_missing() {
        let svc = SearchService::new(
            vec![EngineEntry::new(Stub {
                name: "a",
                behaviour: Behaviour::Results(1),
            })],
            &cfg_with_context(None),
        );
        let out = svc.search(SearchRequest::new("on topic")).await;
        assert!(
            out.warning
                .as_deref()
                .unwrap_or_default()
                .contains("no embedding service"),
            "{:?}",
            out.warning
        );
    }

    #[tokio::test]
    async fn the_caller_vertical_is_reported() {
        let svc = service(vec![Stub {
            name: "a",
            behaviour: Behaviour::Results(1),
        }]);
        let mut req = SearchRequest::new("attention is all you need arxiv");
        req.vertical = Some(Vertical::Docs);
        let out = svc.search(req).await;
        assert_eq!(out.query_understanding.intent, Vertical::Docs);
    }
}

/// Turn a stored answer back into the wire payload.
///
/// The status is recomputed, not restored, because the reference does not store one:
/// a cache hit has no engine telemetry, so its `failed` count is zero and a run that was
/// `partial` when captured replays as `ok` (or `empty` when the set is empty). Doing the
/// same thing is the only way two implementations agree about the same row.
fn replay(
    answer: ferret_store::search::CachedAnswer,
    request: &SearchRequest,
    filters: &ResultFilters,
) -> SearchOutput {
    let mut results: Vec<SearchResultItem> =
        serde_json::from_str(&answer.results).unwrap_or_default();
    // The cache only stores unfiltered answers, so the narrows this call asked for are
    // applied here rather than trusted to have been applied when the answer was stored.
    results.retain(|item| filters.accepts(item, &request.query));
    let engines_used: Vec<String> = serde_json::from_str(&answer.engines_used).unwrap_or_default();
    for item in &mut results {
        item.cached_at = Some(answer.searched_at.clone());
    }
    results.truncate(request.max_results);

    let (status, reason) = compute_status(results.len(), &[], &[]);
    SearchOutput {
        status,
        reason,
        results,
        query: answer.query.clone(),
        engines_used,
        total_time_ms: 0,
        response_time_ms: 0,
        search_time_ms: 0,
        fetch_time_ms: 0,
        query_understanding: QueryUnderstanding {
            intent: crate::intent::resolve(
                &answer.query,
                request.from_date.is_some() || request.to_date.is_some(),
                request.vertical,
            ),
            entities: Vec::new(),
            date_hint: None,
            language: request.language.clone().unwrap_or_else(|| "en".to_string()),
            is_brand_collision_prone: false,
            rewrites: Vec::new(),
            compound_terms: Vec::new(),
        },
        queries_executed: vec![answer.query],
        engine_telemetry: Vec::new(),
        engine_warnings: Vec::new(),
        engine_pool: EnginePool {
            degraded: false,
            healthy: 0,
            reasons: None,
            total: 0,
        },
        evidence: None,
        citations: None,
        images: None,
        brand_collision_warning: None,
        warning: None,
    }
}

/// The answer a cache-only tier gives on a miss.
///
/// An empty result set with a notice, not an error: the caller's question is valid, this
/// tier simply did not have an answer for it.
fn cache_miss(request: &SearchRequest, vertical: Vertical) -> SearchOutput {
    SearchOutput {
        status: SearchStatus::Empty,
        reason: Some(SearchStatusReason::NoResults),
        results: Vec::new(),
        query: request.query.clone(),
        engines_used: Vec::new(),
        total_time_ms: 0,
        response_time_ms: 0,
        search_time_ms: 0,
        fetch_time_ms: 0,
        query_understanding: QueryUnderstanding {
            intent: vertical,
            entities: Vec::new(),
            date_hint: request.from_date.clone().map(|from| {
                ferret_core::types::handwritten::DateHint {
                    from_date: Some(from),
                    to_date: request.to_date.clone(),
                }
            }),
            language: request.language.clone().unwrap_or_else(|| "en".to_string()),
            is_brand_collision_prone: false,
            rewrites: Vec::new(),
            compound_terms: fanout::compound_tokens(&request.query),
        },
        queries_executed: Vec::new(),
        engine_telemetry: Vec::new(),
        engine_warnings: Vec::new(),
        engine_pool: EnginePool {
            degraded: false,
            healthy: 0,
            reasons: None,
            total: 0,
        },
        evidence: None,
        citations: None,
        images: None,
        brand_collision_warning: None,
        warning: Some(
            "cache miss at search_depth=ultra-fast; retry with search_depth=fast or higher"
                .to_string(),
        ),
    }
}

#[cfg(test)]
mod cache_tests {
    use super::tests::{Behaviour, Stub};
    use super::*;
    use ferret_config::Config;

    /// The stub results say "Result N on topic", so every cache test asks a query
    /// those results actually answer — otherwise the off-query guard drops them and the
    /// test measures the guard instead of the store.
    const ON_TOPIC: &str = "on topic";

    fn cached_service(dir: &std::path::Path, stubs: Vec<Stub>) -> SearchService {
        let cfg = Config {
            data_dir: dir.to_path_buf(),
            pool_soft_deadline_ms: 500,
            engine_timeout_ms: 500,
            chronic_deadline_ms: 100,
            cache_enabled: true,
            ..Config::default()
        };
        SearchService::new(stubs.into_iter().map(EngineEntry::new), &cfg)
    }

    /// A scratch directory that two tests cannot share.
    ///
    /// The clock is not enough: these tests run in parallel and two of them can read the same
    /// clock tick, at which point one test's store answers another's query — which showed up as
    /// cache tests failing one run in eight with no defect in the cache. The counter is what
    /// makes it unique; the clock is kept only so a leftover directory says when it was made.
    fn temp_dir() -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "ferret-search-cache-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[tokio::test]
    async fn a_repeated_query_is_served_from_cache() {
        let dir = temp_dir();
        let svc = cached_service(
            &dir,
            vec![Stub {
                name: "good",
                behaviour: Behaviour::Results(3),
            }],
        );

        let first = svc.search(SearchRequest::new(ON_TOPIC)).await;
        assert_eq!(first.engine_telemetry.len(), 1, "the first run dispatched");
        assert!(first.results.iter().all(|r| r.cached_at.is_none()));

        // Distinguishes "the write failed" from "the read missed", which have different causes
        // and only one of them is the cache rung's fault.
        let stored = svc
            .store
            .as_ref()
            .expect("the cache is enabled in this fixture")
            .answer_counts()
            .expect("counts");
        assert_eq!(stored.0, 1, "the first run must have stored its answer");

        let second = svc.search(SearchRequest::new(ON_TOPIC)).await;
        assert!(
            second.engine_telemetry.is_empty(),
            "a cache hit must not dispatch an engine (first run: {} results, status {:?}; \
             second: {} results, status {:?})",
            first.results.len(),
            first.status,
            second.results.len(),
            second.status
        );
        assert_eq!(second.results.len(), first.results.len());
        assert!(
            second.results.iter().all(|r| r.cached_at.is_some()),
            "a replayed result carries when it was captured"
        );
        assert_eq!(second.query, ON_TOPIC);
    }

    #[tokio::test]
    async fn a_degraded_answer_replays_as_healthy_because_it_recomputes() {
        // The reference's behaviour, faithfully: the status is not stored, and a cache
        // hit has no engine telemetry, so the failed count is zero.
        let dir = temp_dir();
        let svc = cached_service(
            &dir,
            vec![
                Stub {
                    name: "good",
                    behaviour: Behaviour::Results(2),
                },
                Stub {
                    name: "bad",
                    behaviour: Behaviour::Fail(EngineFailure::Error("500".into())),
                },
            ],
        );
        let first = svc.search(SearchRequest::new(ON_TOPIC)).await;
        assert_eq!(first.status, ferret_core::SearchStatus::Partial);

        let second = svc.search(SearchRequest::new(ON_TOPIC)).await;
        assert_eq!(second.status, ferret_core::SearchStatus::Ok);
        assert!(second.engine_warnings.is_empty());
    }

    #[tokio::test]
    async fn force_refresh_asks_the_engines_again_and_replaces_the_answer() {
        let dir = temp_dir();
        let svc = cached_service(
            &dir,
            vec![Stub {
                name: "good",
                behaviour: Behaviour::Results(2),
            }],
        );
        let _ = svc.search(SearchRequest::new(ON_TOPIC)).await;

        let mut request = SearchRequest::new(ON_TOPIC);
        request.force_refresh = true;
        let fresh = svc.search(request).await;
        assert_eq!(fresh.engine_telemetry.len(), 1, "force_refresh dispatched");
        assert!(fresh.results.iter().all(|r| r.cached_at.is_none()));
    }

    #[tokio::test]
    async fn an_ultra_fast_hit_is_served_from_cache_without_dispatching() {
        let dir = temp_dir();
        let svc = cached_service(
            &dir,
            vec![Stub {
                name: "good",
                behaviour: Behaviour::Results(3),
            }],
        );
        let _ = svc.search(SearchRequest::new(ON_TOPIC)).await;

        let mut request = SearchRequest::new(ON_TOPIC);
        request.depth = SearchDepth::UltraFast;
        let cached = svc.search(request).await;
        assert!(cached.engine_telemetry.is_empty());
        assert_eq!(cached.results.len(), 3);
        assert!(cached.results.iter().all(|r| r.cached_at.is_some()));
        assert!(cached.warning.is_none());
    }

    #[tokio::test]
    async fn a_narrowed_search_neither_reads_nor_writes_the_answer_cache() {
        let dir = temp_dir();
        let svc = cached_service(
            &dir,
            vec![Stub {
                name: "good",
                behaviour: Behaviour::Results(3),
            }],
        );
        // A narrowed search does not store: the key is the query alone.
        let mut narrowed = SearchRequest::new(ON_TOPIC);
        narrowed.include_domains = vec!["example.com".into()];
        let first = svc.search(narrowed).await;
        assert_eq!(first.results.len(), 3);

        // The unfiltered call must dispatch, not replay the narrowed subset.
        let second = svc.search(SearchRequest::new(ON_TOPIC)).await;
        assert_eq!(
            second.engine_telemetry.len(),
            1,
            "an unfiltered call must not replay a narrowed answer"
        );
    }

    #[tokio::test]
    async fn an_empty_answer_is_not_stored() {
        // A miss today should be a real search tomorrow: caching an empty set would
        // hold a transient block for the whole TTL.
        let dir = temp_dir();
        let svc = cached_service(
            &dir,
            vec![Stub {
                name: "dead",
                behaviour: Behaviour::Fail(EngineFailure::Error("no".into())),
            }],
        );
        let first = svc.search(SearchRequest::new(ON_TOPIC)).await;
        assert!(
            first.results.is_empty(),
            "the stub cannot return results: {} of them",
            first.results.len()
        );
        let second = svc.search(SearchRequest::new(ON_TOPIC)).await;
        // A cache hit would show as zero dispatches, a stored empty answer as one — so the
        // count is the whole assertion, and its value says which of the two happened.
        assert_eq!(
            second.engine_telemetry.len(),
            1,
            "the second run must dispatch again, not replay a stored empty answer \
             (0 dispatches = replayed; results: {})",
            second.results.len()
        );
    }
}

#[cfg(test)]
mod image_tests {
    use super::*;
    use crate::engine::{Engine, EngineFuture, EngineQuery, RawResult};
    use ferret_config::Config;

    /// An image result's two shapes: `url` is the source page, `image_url` is the asset.
    /// Proving that offline matters because the one zero-key image engine cannot be
    /// reached from this host at all.
    #[derive(Debug)]
    struct ImageStub;

    impl Engine for ImageStub {
        fn name(&self) -> &'static str {
            "ddg-image"
        }
        fn search<'a>(&'a self, _q: &'a EngineQuery) -> EngineFuture<'a> {
            Box::pin(async move {
                Ok(vec![RawResult {
                    image_url: Some("https://img.example/panda.jpg".to_string()),
                    thumbnail_url: Some("https://img.example/panda-t.jpg".to_string()),
                    width: Some(1200),
                    height: Some(800),
                    title: "Red panda".to_string(),
                    url: "https://blog.example/red-pandas".to_string(),
                    snippet: "A blog".to_string(),
                    published_date: None,
                    rank: 1,
                }])
            })
        }
    }

    fn service() -> SearchService {
        let cfg = Config {
            data_dir: std::env::temp_dir().join(format!(
                "ferret-image-test-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            )),
            cache_enabled: false,
            pool_soft_deadline_ms: 500,
            engine_timeout_ms: 500,
            ..Config::default()
        };
        SearchService::new(vec![EngineEntry::new(ImageStub)], &cfg)
    }

    #[tokio::test]
    async fn an_images_call_builds_the_array_from_the_asset_url() {
        let mut request = SearchRequest::new("red panda");
        request.vertical = Some(ferret_core::Vertical::Images);
        let output = service().search(request).await;

        let images = output
            .images
            .expect("an images call always carries the array");
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].url, "https://img.example/panda.jpg");
        assert_eq!(
            images[0].source_url, "https://blog.example/red-pandas",
            "the source page is the result's url, the asset is the image's"
        );
        assert_eq!(images[0].width, Some(1200));
        assert_eq!(images[0].height, Some(800));
        assert_eq!(
            images[0].thumbnail_url.as_deref(),
            Some("https://img.example/panda-t.jpg")
        );
    }

    #[tokio::test]
    async fn a_general_call_does_not_carry_images_it_was_not_asked_for() {
        let output = service().search(SearchRequest::new("red panda")).await;
        assert!(
            output.images.is_none(),
            "a result carrying an image is not a request for images"
        );
    }

    #[tokio::test]
    async fn the_result_keeps_its_own_image_fields() {
        let mut request = SearchRequest::new("red panda");
        request.vertical = Some(ferret_core::Vertical::Images);
        let output = service().search(request).await;
        assert_eq!(output.results.len(), 1);
        assert_eq!(
            output.results[0].image_url.as_deref(),
            Some("https://img.example/panda.jpg")
        );
        assert_eq!(output.results[0].url, "https://blog.example/red-pandas");
    }
}
