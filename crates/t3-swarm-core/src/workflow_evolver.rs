//! AFlow-lite workflow evolution and proper scoring rules for `t3-swarm`.
//!
//! Provides deterministic, pure-Rust implementations of:
//! - UCB1-guided MCTS workflow archive and safe graph mutation operators
//!   (`AddCriticRound`, `AddVerifierGate`, `PruneRedundantNode`, `SwitchSparseTopology`)
//!   with parent-chain backpropagation and 3D Pareto frontier extraction over
//!   `(maximize pass_rate, minimize avg_tokens, minimize avg_latency_ms)`.
//! - Strictly proper scoring rules (Brier score, Brier skill reward, clipped log score),
//!   a collusion-guarded leave-one-out BTS-inspired peer-prediction bonus, and
//!   soft-probabilistic conjugate updates for `BetaBinomialCalibration`.

use std::collections::{HashMap, HashSet, VecDeque};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::error::CoreError;
use crate::reliability::{BetaBinomialCalibration, PROB_EPS};

/// Variance threshold below which peer probability reports are treated as flat collusion.
const FLAT_REPORT_VAR_EPS: f64 = 1e-12;

/// Minimum effective sample weight applied during soft-probabilistic calibration updates.
const MIN_EFFECTIVE_WEIGHT: f64 = 0.25;

/// Symmetric clamp bound for the peer-prediction bonus passed into calibration updates.
const MAX_CALIBRATION_PEER_BONUS: f64 = 0.5;

/// Errors returned by workflow evolution and proper scoring operations.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum EvolverError {
    #[error("Invalid parameter '{name}': {reason}")]
    InvalidParameter { name: &'static str, reason: String },

    #[error("Empty input for '{0}'")]
    EmptyInput(&'static str),

    #[error("Node not found: {0}")]
    NodeNotFound(String),

    #[error("Unsafe mutation: {0}")]
    UnsafeMutation(String),
}

impl From<EvolverError> for CoreError {
    fn from(err: EvolverError) -> Self {
        Self::InvalidArgument(err.to_string())
    }
}

fn validate_non_empty_str(name: &'static str, value: &str) -> Result<(), EvolverError> {
    if value.trim().is_empty() {
        return Err(EvolverError::InvalidParameter {
            name,
            reason: "must not be empty or whitespace-only".to_string(),
        });
    }
    Ok(())
}

fn validate_unit_prob(name: &'static str, value: f64) -> Result<(), EvolverError> {
    if !value.is_finite() || !(0.0..=1.0).contains(&value) {
        return Err(EvolverError::InvalidParameter {
            name,
            reason: format!("must be finite and in [0, 1], got {value}"),
        });
    }
    Ok(())
}

fn validate_non_negative_finite(name: &'static str, value: f64) -> Result<(), EvolverError> {
    if !value.is_finite() || value < 0.0 {
        return Err(EvolverError::InvalidParameter {
            name,
            reason: format!("must be finite and >= 0, got {value}"),
        });
    }
    Ok(())
}

fn validate_positive_finite(name: &'static str, value: f64) -> Result<(), EvolverError> {
    if !value.is_finite() || value <= 0.0 {
        return Err(EvolverError::InvalidParameter {
            name,
            reason: format!("must be finite and > 0, got {value}"),
        });
    }
    Ok(())
}

fn validate_eps(eps: f64) -> Result<(), EvolverError> {
    if !eps.is_finite() || eps <= 0.0 || eps >= 0.5 {
        return Err(EvolverError::InvalidParameter {
            name: "eps",
            reason: format!("must be finite and strictly in (0, 0.5), got {eps}"),
        });
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 1. AFlow-lite MCTS / UCB1 Workflow Archive & Evolution
// ---------------------------------------------------------------------------

/// Communication topology family for a workflow graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TopologyKind {
    Dense,
    SparseDag,
    HubAndSpoke,
    LayeredPipeline,
}

impl TopologyKind {
    /// Canonical lowercase snake_case representation.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Dense => "dense",
            Self::SparseDag => "sparse_dag",
            Self::HubAndSpoke => "hub_and_spoke",
            Self::LayeredPipeline => "layered_pipeline",
        }
    }
}

/// Functional stage category of a node in a workflow graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StageNodeKind {
    Planner,
    Worker,
    Critic,
    Verifier,
    Synthesizer,
}

impl StageNodeKind {
    /// Canonical lowercase snake_case representation.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Planner => "planner",
            Self::Worker => "worker",
            Self::Critic => "critic",
            Self::Verifier => "verifier",
            Self::Synthesizer => "synthesizer",
        }
    }

    fn stage_rank(self) -> u8 {
        match self {
            Self::Planner => 0,
            Self::Worker => 1,
            Self::Critic => 2,
            Self::Verifier => 3,
            Self::Synthesizer => 4,
        }
    }
}

/// A single stage node within a directed acyclic workflow graph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorkflowStageNode {
    pub node_id: String,
    pub label: String,
    pub kind: StageNodeKind,
    pub role: String,
    pub redundant: bool,
}

/// A directed execution edge between two workflow stage nodes.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct WorkflowEdge {
    pub from: String,
    pub to: String,
}

/// Directed acyclic workflow graph representing one candidate swarm protocol.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WorkflowGraph {
    pub name: String,
    pub topology: TopologyKind,
    pub nodes: Vec<WorkflowStageNode>,
    pub edges: Vec<WorkflowEdge>,
}

impl WorkflowGraph {
    /// Validate graph naming, node uniqueness, edge endpoints, duplicate edges,
    /// self-loops, and acyclicity via Kahn's topological sort.
    pub fn validate(&self) -> Result<(), EvolverError> {
        validate_non_empty_str("name", &self.name)?;
        if self.nodes.is_empty() {
            return Err(EvolverError::EmptyInput("nodes"));
        }

        let mut node_indices: HashMap<&str, usize> = HashMap::with_capacity(self.nodes.len());
        for (idx, node) in self.nodes.iter().enumerate() {
            validate_non_empty_str("node_id", &node.node_id)?;
            validate_non_empty_str("label", &node.label)?;
            validate_non_empty_str("role", &node.role)?;
            if node_indices.insert(node.node_id.as_str(), idx).is_some() {
                return Err(EvolverError::InvalidParameter {
                    name: "node_id",
                    reason: format!("duplicate node_id '{}'", node.node_id),
                });
            }
        }

        let mut indegree = vec![0usize; self.nodes.len()];
        let mut adj = vec![Vec::new(); self.nodes.len()];
        let mut seen_edges: HashSet<(&str, &str)> = HashSet::with_capacity(self.edges.len());

        for edge in &self.edges {
            let &from_idx = node_indices
                .get(edge.from.as_str())
                .ok_or_else(|| EvolverError::NodeNotFound(edge.from.clone()))?;
            let &to_idx = node_indices
                .get(edge.to.as_str())
                .ok_or_else(|| EvolverError::NodeNotFound(edge.to.clone()))?;
            if from_idx == to_idx {
                return Err(EvolverError::InvalidParameter {
                    name: "edges",
                    reason: format!("self-loop detected on node '{}'", edge.from),
                });
            }
            if !seen_edges.insert((edge.from.as_str(), edge.to.as_str())) {
                return Err(EvolverError::InvalidParameter {
                    name: "edges",
                    reason: format!("duplicate edge '{}' -> '{}'", edge.from, edge.to),
                });
            }
            adj[from_idx].push(to_idx);
            indegree[to_idx] += 1;
        }

        let mut queue: VecDeque<usize> = indegree
            .iter()
            .enumerate()
            .filter_map(|(idx, &deg)| (deg == 0).then_some(idx))
            .collect();
        let mut visited = 0usize;
        while let Some(u) = queue.pop_front() {
            visited += 1;
            for &v in &adj[u] {
                indegree[v] -= 1;
                if indegree[v] == 0 {
                    queue.push_back(v);
                }
            }
        }
        if visited != self.nodes.len() {
            return Err(EvolverError::InvalidParameter {
                name: "edges",
                reason: "workflow graph contains a directed cycle".to_string(),
            });
        }

        Ok(())
    }

    /// Count nodes with `StageNodeKind::Critic`.
    pub fn critic_count(&self) -> usize {
        self.nodes
            .iter()
            .filter(|n| n.kind == StageNodeKind::Critic)
            .count()
    }

    /// Count nodes with `StageNodeKind::Verifier`.
    pub fn verifier_count(&self) -> usize {
        self.nodes
            .iter()
            .filter(|n| n.kind == StageNodeKind::Verifier)
            .count()
    }

    /// Count nodes with `StageNodeKind::Worker`.
    pub fn worker_count(&self) -> usize {
        self.nodes
            .iter()
            .filter(|n| n.kind == StageNodeKind::Worker)
            .count()
    }
}

/// Safe structural mutation operator applied to expand an archive node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum MutationOperator {
    /// Insert a redundant critic stage immediately downstream of `after_node_id`.
    AddCriticRound { after_node_id: String },
    /// Insert a non-redundant verifier gate immediately downstream of `after_node_id`.
    AddVerifierGate { after_node_id: String },
    /// Remove a node marked `redundant` and rewire its incoming edges to its outgoing edges.
    PruneRedundantNode { node_id: String },
    /// Rewire edges into a sparse topology (`sparse_dag`, `hub_and_spoke`, or `layered_pipeline`).
    /// Rejects `dense` and no-op transitions matching the current topology.
    SwitchSparseTopology { target: TopologyKind },
}

/// Running empirical metrics accumulated on a single archive node.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
pub struct WorkflowMetrics {
    pub pass_rate: f64,
    pub avg_tokens: f64,
    pub avg_latency_ms: f64,
    pub samples: u64,
}

/// A single candidate workflow stored in the MCTS archive tree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ArchiveNode {
    pub archive_id: u64,
    pub parent_id: Option<u64>,
    pub applied_mutation: Option<MutationOperator>,
    pub graph: WorkflowGraph,
    pub metrics: WorkflowMetrics,
    pub visits: u64,
    pub total_reward: f64,
    pub children: Vec<u64>,
}

impl ArchiveNode {
    /// Mean backpropagated reward across all visits (`0.0` when unvisited).
    pub fn mean_reward(&self) -> f64 {
        if self.visits == 0 {
            0.0
        } else {
            self.total_reward / self.visits as f64
        }
    }
}

/// Hyperparameters and safety limits controlling workflow evolution.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorkflowArchiveConfig {
    pub exploration_c: f64,
    pub token_penalty_weight: f64,
    pub latency_penalty_weight: f64,
    pub token_scale: f64,
    pub latency_scale_ms: f64,
    pub max_critic_rounds: usize,
    pub max_verifier_gates: usize,
    pub min_nodes: usize,
}

impl Default for WorkflowArchiveConfig {
    fn default() -> Self {
        Self {
            exploration_c: std::f64::consts::SQRT_2,
            token_penalty_weight: 0.15,
            latency_penalty_weight: 0.10,
            token_scale: 10_000.0,
            latency_scale_ms: 30_000.0,
            max_critic_rounds: 3,
            max_verifier_gates: 3,
            min_nodes: 2,
        }
    }
}

impl WorkflowArchiveConfig {
    /// Validate that exploration, penalty weights, scales, and minimum node limits are sane.
    pub fn validate(&self) -> Result<(), EvolverError> {
        validate_non_negative_finite("exploration_c", self.exploration_c)?;
        validate_non_negative_finite("token_penalty_weight", self.token_penalty_weight)?;
        validate_non_negative_finite("latency_penalty_weight", self.latency_penalty_weight)?;
        validate_positive_finite("token_scale", self.token_scale)?;
        validate_positive_finite("latency_scale_ms", self.latency_scale_ms)?;
        if self.min_nodes == 0 {
            return Err(EvolverError::InvalidParameter {
                name: "min_nodes",
                reason: "must be >= 1".to_string(),
            });
        }
        Ok(())
    }
}

/// Compute the UCB1 selection score for a candidate node.
///
/// Returns `f64::INFINITY` when `node_visits == 0` so unvisited candidates are
/// explored first. Otherwise computes:
/// `mean_reward + exploration_c * sqrt(ln(parent_visits.max(1)) / node_visits)`.
pub fn ucb1_score(
    mean_reward: f64,
    parent_visits: u64,
    node_visits: u64,
    exploration_c: f64,
) -> Result<f64, EvolverError> {
    if !mean_reward.is_finite() {
        return Err(EvolverError::InvalidParameter {
            name: "mean_reward",
            reason: format!("must be finite, got {mean_reward}"),
        });
    }
    validate_non_negative_finite("exploration_c", exploration_c)?;
    if node_visits == 0 {
        return Ok(f64::INFINITY);
    }
    let parent_term = (parent_visits.max(1) as f64).ln();
    let bonus = exploration_c * (parent_term / node_visits as f64).sqrt();
    Ok(mean_reward + bonus)
}

/// Tree-structured workflow archive evolved via UCB1 selection and safe mutations.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorkflowArchive {
    config: WorkflowArchiveConfig,
    nodes: Vec<ArchiveNode>,
    next_node_seq: u64,
}

impl WorkflowArchive {
    /// Initialize a new archive rooted at `root_graph` (`archive_id = 0`).
    pub fn new(
        root_graph: WorkflowGraph,
        config: WorkflowArchiveConfig,
    ) -> Result<Self, EvolverError> {
        config.validate()?;
        root_graph.validate()?;
        let root = ArchiveNode {
            archive_id: 0,
            parent_id: None,
            applied_mutation: None,
            graph: root_graph,
            metrics: WorkflowMetrics::default(),
            visits: 0,
            total_reward: 0.0,
            children: Vec::new(),
        };
        Ok(Self {
            config,
            nodes: vec![root],
            next_node_seq: 1,
        })
    }

    /// Return the archive configuration.
    pub fn config(&self) -> &WorkflowArchiveConfig {
        &self.config
    }

    /// Compute scalarized evaluation reward:
    /// `pass_rate - w_tok * (avg_tokens / token_scale) - w_lat * (avg_latency_ms / latency_scale_ms)`.
    pub fn compute_reward(
        &self,
        pass_rate: f64,
        avg_tokens: f64,
        avg_latency_ms: f64,
    ) -> Result<f64, EvolverError> {
        validate_unit_prob("pass_rate", pass_rate)?;
        validate_non_negative_finite("avg_tokens", avg_tokens)?;
        validate_non_negative_finite("avg_latency_ms", avg_latency_ms)?;
        let token_penalty =
            self.config.token_penalty_weight * (avg_tokens / self.config.token_scale);
        let latency_penalty =
            self.config.latency_penalty_weight * (avg_latency_ms / self.config.latency_scale_ms);
        Ok(pass_rate - token_penalty - latency_penalty)
    }

    /// Select the archive node with the highest UCB1 score.
    ///
    /// Unvisited nodes yield `f64::INFINITY` and are selected first; ties always
    /// resolve deterministically to the lowest `archive_id`. The root visit count
    /// serves as the global parent evaluation horizon.
    pub fn select_ucb1(&self) -> Result<u64, EvolverError> {
        if self.nodes.is_empty() {
            return Err(EvolverError::EmptyInput("nodes"));
        }
        let parent_visits = self.nodes[0].visits.max(1);
        let mut best_id = self.nodes[0].archive_id;
        let mut best_score = ucb1_score(
            self.nodes[0].mean_reward(),
            parent_visits,
            self.nodes[0].visits,
            self.config.exploration_c,
        )?;

        for node in self.nodes.iter().skip(1) {
            let score = ucb1_score(
                node.mean_reward(),
                parent_visits,
                node.visits,
                self.config.exploration_c,
            )?;
            let better = score > best_score || (score == best_score && node.archive_id < best_id);
            if better {
                best_score = score;
                best_id = node.archive_id;
            }
        }
        Ok(best_id)
    }

    /// Apply a safe mutation operator to `parent_id` and append the resulting child node.
    ///
    /// Enforces `max_critic_rounds`, `max_verifier_gates`, and `min_nodes`, refuses to
    /// prune non-redundant nodes or the last remaining worker/verifier, rewires edges
    /// around pruned nodes, and rejects `TopologyKind::Dense` or no-op transitions for
    /// `SwitchSparseTopology`.
    pub fn mutate_and_expand(
        &mut self,
        parent_id: u64,
        op: MutationOperator,
    ) -> Result<u64, EvolverError> {
        let parent_idx = self.archive_index(parent_id)?;
        let mut graph = self.nodes[parent_idx].graph.clone();

        match op.clone() {
            MutationOperator::AddCriticRound { after_node_id } => {
                let current_critics = graph.critic_count();
                if current_critics >= self.config.max_critic_rounds {
                    return Err(EvolverError::UnsafeMutation(format!(
                        "cannot add critic round: already at max_critic_rounds ({})",
                        self.config.max_critic_rounds
                    )));
                }
                let node_id = self.next_unique_node_id(&graph, "critic");
                let new_node = WorkflowStageNode {
                    node_id,
                    label: format!("Critic round {}", current_critics + 1),
                    kind: StageNodeKind::Critic,
                    role: "critic".to_string(),
                    redundant: true,
                };
                splice_node_after(&mut graph, &after_node_id, new_node)?;
            }
            MutationOperator::AddVerifierGate { after_node_id } => {
                let current_verifiers = graph.verifier_count();
                if current_verifiers >= self.config.max_verifier_gates {
                    return Err(EvolverError::UnsafeMutation(format!(
                        "cannot add verifier gate: already at max_verifier_gates ({})",
                        self.config.max_verifier_gates
                    )));
                }
                let node_id = self.next_unique_node_id(&graph, "verifier");
                let new_node = WorkflowStageNode {
                    node_id,
                    label: format!("Verifier gate {}", current_verifiers + 1),
                    kind: StageNodeKind::Verifier,
                    role: "verifier".to_string(),
                    redundant: false,
                };
                splice_node_after(&mut graph, &after_node_id, new_node)?;
            }
            MutationOperator::PruneRedundantNode { node_id } => {
                prune_redundant_node(&mut graph, &node_id, self.config.min_nodes)?;
            }
            MutationOperator::SwitchSparseTopology { target } => {
                switch_sparse_topology(&mut graph, target)?;
            }
        }

        graph.validate()?;
        let new_archive_id = self
            .nodes
            .iter()
            .map(|n| n.archive_id)
            .max()
            .map_or(0, |m| m.saturating_add(1));

        let child = ArchiveNode {
            archive_id: new_archive_id,
            parent_id: Some(parent_id),
            applied_mutation: Some(op),
            graph,
            metrics: WorkflowMetrics::default(),
            visits: 0,
            total_reward: 0.0,
            children: Vec::new(),
        };
        self.nodes[parent_idx].children.push(new_archive_id);
        self.nodes.push(child);
        Ok(new_archive_id)
    }

    /// Record one evaluation observation on `archive_id` and backpropagate
    /// `visits += 1` and `total_reward += reward` up the ancestor chain to root.
    ///
    /// Running averages (`pass_rate`, `avg_tokens`, `avg_latency_ms`, `samples`) are
    /// updated only on the evaluated node; ancestors receive visit/reward propagation.
    pub fn record_evaluation(
        &mut self,
        archive_id: u64,
        pass_rate: f64,
        avg_tokens: f64,
        avg_latency_ms: f64,
    ) -> Result<f64, EvolverError> {
        let reward = self.compute_reward(pass_rate, avg_tokens, avg_latency_ms)?;

        // Validate the entire ancestor chain before mutating state.
        let mut chain = Vec::new();
        let mut cursor = Some(archive_id);
        let max_hops = self.nodes.len();
        while let Some(id) = cursor {
            if chain.len() > max_hops {
                return Err(EvolverError::UnsafeMutation(
                    "cycle detected in archive parent chain".to_string(),
                ));
            }
            let idx = self.archive_index(id)?;
            chain.push(idx);
            cursor = self.nodes[idx].parent_id;
        }

        let target_idx = chain[0];
        let metrics = &mut self.nodes[target_idx].metrics;
        let prev_n = metrics.samples as f64;
        let next_samples = metrics.samples.saturating_add(1);
        let denom = next_samples as f64;
        metrics.pass_rate = (metrics.pass_rate * prev_n + pass_rate) / denom;
        metrics.avg_tokens = (metrics.avg_tokens * prev_n + avg_tokens) / denom;
        metrics.avg_latency_ms = (metrics.avg_latency_ms * prev_n + avg_latency_ms) / denom;
        metrics.samples = next_samples;

        for idx in chain {
            self.nodes[idx].visits = self.nodes[idx].visits.saturating_add(1);
            self.nodes[idx].total_reward += reward;
        }

        Ok(reward)
    }

    /// Borrow all archive nodes.
    pub fn nodes(&self) -> &[ArchiveNode] {
        &self.nodes
    }

    /// Look up an archive node by `archive_id`.
    pub fn get(&self, archive_id: u64) -> Option<&ArchiveNode> {
        self.nodes.iter().find(|n| n.archive_id == archive_id)
    }

    /// Return all evaluated (`metrics.samples > 0`) non-dominated nodes across
    /// `(maximize pass_rate, minimize avg_tokens, minimize avg_latency_ms)` in
    /// ascending `archive_id` order.
    pub fn pareto_frontier(&self) -> Vec<&ArchiveNode> {
        let evaluated: Vec<&ArchiveNode> = self
            .nodes
            .iter()
            .filter(|n| n.metrics.samples > 0)
            .collect();

        let mut frontier: Vec<&ArchiveNode> = evaluated
            .iter()
            .copied()
            .filter(|candidate| {
                !evaluated.iter().any(|other| {
                    other.archive_id != candidate.archive_id
                        && dominates(&other.metrics, &candidate.metrics)
                })
            })
            .collect();

        frontier.sort_by_key(|n| n.archive_id);
        frontier
    }

    fn archive_index(&self, archive_id: u64) -> Result<usize, EvolverError> {
        self.nodes
            .iter()
            .position(|n| n.archive_id == archive_id)
            .ok_or_else(|| EvolverError::NodeNotFound(format!("archive_id {archive_id}")))
    }

    fn next_unique_node_id(&mut self, graph: &WorkflowGraph, prefix: &str) -> String {
        loop {
            let candidate = format!("{prefix}_{}", self.next_node_seq);
            self.next_node_seq = self.next_node_seq.saturating_add(1);
            if !graph.nodes.iter().any(|n| n.node_id == candidate) {
                return candidate;
            }
        }
    }
}

fn dominates(a: &WorkflowMetrics, b: &WorkflowMetrics) -> bool {
    let not_worse = a.pass_rate >= b.pass_rate
        && a.avg_tokens <= b.avg_tokens
        && a.avg_latency_ms <= b.avg_latency_ms;
    let strictly_better = a.pass_rate > b.pass_rate
        || a.avg_tokens < b.avg_tokens
        || a.avg_latency_ms < b.avg_latency_ms;
    not_worse && strictly_better
}

/// Insert `new_node` directly after `after_node_id` via vertex split: all former
/// outgoing edges from `after_node_id` are redirected to leave `new_node`, and
/// `after_node_id -> new_node` is added. Preserves acyclicity on any DAG.
fn splice_node_after(
    graph: &mut WorkflowGraph,
    after_node_id: &str,
    new_node: WorkflowStageNode,
) -> Result<(), EvolverError> {
    let pos = graph
        .nodes
        .iter()
        .position(|n| n.node_id == after_node_id)
        .ok_or_else(|| EvolverError::NodeNotFound(after_node_id.to_string()))?;

    let new_id = new_node.node_id.clone();
    for edge in &mut graph.edges {
        if edge.from == after_node_id {
            edge.from = new_id.clone();
        }
    }
    graph.edges.push(WorkflowEdge {
        from: after_node_id.to_string(),
        to: new_id,
    });
    graph.nodes.insert(pos + 1, new_node);
    Ok(())
}

fn prune_redundant_node(
    graph: &mut WorkflowGraph,
    node_id: &str,
    min_nodes: usize,
) -> Result<(), EvolverError> {
    let pos = graph
        .nodes
        .iter()
        .position(|n| n.node_id == node_id)
        .ok_or_else(|| EvolverError::NodeNotFound(node_id.to_string()))?;

    if graph.nodes.len() <= min_nodes {
        return Err(EvolverError::UnsafeMutation(format!(
            "cannot prune '{node_id}': graph is already at min_nodes ({min_nodes})"
        )));
    }

    let node = &graph.nodes[pos];
    if !node.redundant {
        return Err(EvolverError::UnsafeMutation(format!(
            "cannot prune non-redundant node '{node_id}'"
        )));
    }
    if node.kind == StageNodeKind::Worker && graph.worker_count() <= 1 {
        return Err(EvolverError::UnsafeMutation(format!(
            "cannot prune '{node_id}': it is the last remaining worker"
        )));
    }
    if node.kind == StageNodeKind::Verifier && graph.verifier_count() <= 1 {
        return Err(EvolverError::UnsafeMutation(format!(
            "cannot prune '{node_id}': it is the last remaining verifier"
        )));
    }

    let mut incoming = Vec::new();
    let mut outgoing = Vec::new();
    let mut retained_edges = Vec::with_capacity(graph.edges.len());
    let mut edge_set: HashSet<(String, String)> = HashSet::with_capacity(graph.edges.len());

    for edge in graph.edges.drain(..) {
        if edge.to == node_id {
            incoming.push(edge.from);
        } else if edge.from == node_id {
            outgoing.push(edge.to);
        } else {
            edge_set.insert((edge.from.clone(), edge.to.clone()));
            retained_edges.push(edge);
        }
    }

    for src in &incoming {
        for dst in &outgoing {
            if src != dst && edge_set.insert((src.clone(), dst.clone())) {
                retained_edges.push(WorkflowEdge {
                    from: src.clone(),
                    to: dst.clone(),
                });
            }
        }
    }

    graph.nodes.remove(pos);
    graph.edges = retained_edges;
    Ok(())
}

/// Rewire `graph` edges to a sparse acyclic topology.
///
/// Rejects `TopologyKind::Dense` (not a sparse target) and no-op switches where
/// `target == graph.topology`.
fn switch_sparse_topology(
    graph: &mut WorkflowGraph,
    target: TopologyKind,
) -> Result<(), EvolverError> {
    if target == TopologyKind::Dense {
        return Err(EvolverError::UnsafeMutation(
            "cannot switch to dense topology via SwitchSparseTopology".to_string(),
        ));
    }
    if target == graph.topology {
        return Err(EvolverError::UnsafeMutation(format!(
            "workflow is already using topology '{}'",
            target.as_str()
        )));
    }

    let edges = match target {
        TopologyKind::Dense => unreachable!("dense rejected above"),
        TopologyKind::HubAndSpoke => build_hub_and_spoke_edges(&graph.nodes),
        TopologyKind::SparseDag => build_layered_edges(&graph.nodes, false),
        TopologyKind::LayeredPipeline => build_layered_edges(&graph.nodes, true),
    };

    graph.topology = target;
    graph.edges = edges;
    Ok(())
}

fn build_hub_and_spoke_edges(nodes: &[WorkflowStageNode]) -> Vec<WorkflowEdge> {
    let hub_idx = nodes
        .iter()
        .position(|n| n.kind == StageNodeKind::Planner)
        .or_else(|| nodes.iter().position(|n| n.kind == StageNodeKind::Synthesizer))
        .unwrap_or(0);
    let hub_id = &nodes[hub_idx].node_id;
    nodes
        .iter()
        .enumerate()
        .filter(|(idx, _)| *idx != hub_idx)
        .map(|(_, node)| WorkflowEdge {
            from: hub_id.clone(),
            to: node.node_id.clone(),
        })
        .collect()
}

/// Build stage-ordered DAG edges between consecutive non-empty layers.
///
/// When `full_adjacent` is `true` (`LayeredPipeline`), connects every node in layer `k`
/// to every node in layer `k + 1`. When `false` (`SparseDag`), uses minimal covering
/// modulo links (`i -> i % next.len()` and `j % cur.len() -> j`) so every node stays
/// connected without dense bipartite fan-out. If all nodes share one stage kind, falls
/// back to a linear chain.
fn build_layered_edges(nodes: &[WorkflowStageNode], full_adjacent: bool) -> Vec<WorkflowEdge> {
    if nodes.len() <= 1 {
        return Vec::new();
    }

    let mut ordered: Vec<(u8, usize, &str)> = nodes
        .iter()
        .enumerate()
        .map(|(idx, node)| (node.kind.stage_rank(), idx, node.node_id.as_str()))
        .collect();
    ordered.sort_by_key(|&(rank, idx, _)| (rank, idx));

    let mut layers: Vec<Vec<&str>> = Vec::new();
    let mut prev_rank: Option<u8> = None;
    for (rank, _, node_id) in &ordered {
        if prev_rank != Some(*rank) {
            layers.push(vec![*node_id]);
            prev_rank = Some(*rank);
        } else if let Some(last) = layers.last_mut() {
            last.push(*node_id);
        }
    }

    if layers.len() == 1 {
        return layers[0]
            .windows(2)
            .map(|w| WorkflowEdge {
                from: w[0].to_string(),
                to: w[1].to_string(),
            })
            .collect();
    }

    let mut edges = Vec::new();
    let mut seen: HashSet<(usize, usize)> = HashSet::new();
    for pair in layers.windows(2) {
        let cur = &pair[0];
        let next = &pair[1];
        if full_adjacent {
            for &src in cur {
                for &dst in next {
                    edges.push(WorkflowEdge {
                        from: src.to_string(),
                        to: dst.to_string(),
                    });
                }
            }
        } else {
            seen.clear();
            for (i, &src) in cur.iter().enumerate() {
                let j = i % next.len();
                if seen.insert((i, j)) {
                    edges.push(WorkflowEdge {
                        from: src.to_string(),
                        to: next[j].to_string(),
                    });
                }
            }
            for (j, &dst) in next.iter().enumerate() {
                let i = j % cur.len();
                if seen.insert((i, j)) {
                    edges.push(WorkflowEdge {
                        from: cur[i].to_string(),
                        to: dst.to_string(),
                    });
                }
            }
        }
    }
    edges
}

// ---------------------------------------------------------------------------
// 2. Proper Scoring Rules & Peer-Prediction Bonus
// ---------------------------------------------------------------------------

/// Compute the strictly proper Brier score `(reported_prob - y)^2` in `[0, 1]`.
pub fn brier_score(reported_prob: f64, outcome: bool) -> Result<f64, EvolverError> {
    validate_unit_prob("reported_prob", reported_prob)?;
    let y = if outcome { 1.0 } else { 0.0 };
    let diff = reported_prob - y;
    Ok(diff * diff)
}

/// Compute the Brier skill reward `1.0 - brier_score(reported_prob, outcome)` in `[0, 1]`.
pub fn brier_skill_reward(reported_prob: f64, outcome: bool) -> Result<f64, EvolverError> {
    Ok(1.0 - brier_score(reported_prob, outcome)?)
}

/// Compute the strictly proper clipped logarithmic score:
/// `ln(p_clamped)` when `outcome` is `true`, else `ln(1 - p_clamped)`,
/// where `p_clamped = reported_prob.clamp(eps, 1.0 - eps)`.
///
/// Callers typically pass `crate::reliability::PROB_EPS` for `eps`.
pub fn log_score(reported_prob: f64, outcome: bool, eps: f64) -> Result<f64, EvolverError> {
    validate_unit_prob("reported_prob", reported_prob)?;
    validate_eps(eps)?;
    let p = reported_prob.clamp(eps, 1.0 - eps);
    Ok(if outcome { p.ln() } else { (1.0 - p).ln() })
}

/// A single agent's probability report paired with its prediction of peer mean.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PeerReport {
    pub agent_id: String,
    pub reported_prob: f64,
    pub predicted_peer_mean: f64,
}

/// Per-agent decomposition of the leave-one-out peer-prediction bonus.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PeerPredictionScore {
    pub agent_id: String,
    pub information_score: f64,
    pub prediction_score: f64,
    pub total_bonus: f64,
}

/// Compute collusion-guarded BTS-inspired leave-one-out peer-prediction bonuses.
///
/// Exact formulas for agent `i` when `reports.len() >= 2` and report variance `> 1e-12`:
/// - Leave-one-out peer mean: `m_{-i} = (sum_j p_j - p_i) / (n - 1)`.
/// - `information_score = D_KL(Bernoulli(p_c) || Bernoulli(m_c))` where `p_c` and `m_c`
///   are clamped to `[eps, 1 - eps]` (floored at `0.0` against floating-point round-off).
/// - `prediction_score = -(predicted_peer_mean_i - m_{-i})^2` in `[-1, 0]`.
/// - `total_bonus = (information_score + prediction_score).clamp(-1.0, 1.0)`.
///
/// When `reports.len() == 1`, or when all reported probabilities are effectively
/// identical (variance `<= 1e-12`), every agent receives zero scores to prevent
/// flat collusive rewards.
pub fn peer_prediction_bonus(
    reports: &[PeerReport],
    eps: f64,
) -> Result<Vec<PeerPredictionScore>, EvolverError> {
    if reports.is_empty() {
        return Err(EvolverError::EmptyInput("reports"));
    }
    validate_eps(eps)?;
    for report in reports {
        validate_non_empty_str("agent_id", &report.agent_id)?;
        validate_unit_prob("reported_prob", report.reported_prob)?;
        validate_unit_prob("predicted_peer_mean", report.predicted_peer_mean)?;
    }

    if reports.len() == 1 {
        return Ok(vec![PeerPredictionScore {
            agent_id: reports[0].agent_id.clone(),
            information_score: 0.0,
            prediction_score: 0.0,
            total_bonus: 0.0,
        }]);
    }

    let n = reports.len() as f64;
    let total_prob: f64 = reports.iter().map(|r| r.reported_prob).sum();
    let global_mean = total_prob / n;
    let variance = reports
        .iter()
        .map(|r| {
            let d = r.reported_prob - global_mean;
            d * d
        })
        .sum::<f64>()
        / n;

    if variance <= FLAT_REPORT_VAR_EPS {
        return Ok(reports
            .iter()
            .map(|r| PeerPredictionScore {
                agent_id: r.agent_id.clone(),
                information_score: 0.0,
                prediction_score: 0.0,
                total_bonus: 0.0,
            })
            .collect());
    }

    let mut scores = Vec::with_capacity(reports.len());
    for report in reports {
        let peer_mean = ((total_prob - report.reported_prob) / (n - 1.0)).clamp(0.0, 1.0);
        let p_c = report.reported_prob.clamp(eps, 1.0 - eps);
        let m_c = peer_mean.clamp(eps, 1.0 - eps);

        let raw_info = p_c * (p_c / m_c).ln() + (1.0 - p_c) * ((1.0 - p_c) / (1.0 - m_c)).ln();
        let information_score = raw_info.max(0.0);

        let pred_err = report.predicted_peer_mean - peer_mean;
        let prediction_score = -(pred_err * pred_err);
        let total_bonus = (information_score + prediction_score).clamp(-1.0, 1.0);

        scores.push(PeerPredictionScore {
            agent_id: report.agent_id.clone(),
            information_score,
            prediction_score,
            total_bonus,
        });
    }

    Ok(scores)
}

/// Audit summary of a single proper-score-weighted Beta-Binomial calibration update.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CalibrationScoreUpdate {
    pub alpha_sens_delta: f64,
    pub beta_sens_delta: f64,
    pub alpha_spec_delta: f64,
    pub beta_spec_delta: f64,
    pub brier: f64,
    pub log_score: f64,
    /// Clamped peer-prediction bonus in `[-0.5, 0.5]` used to weight the update.
    pub peer_bonus: f64,
    pub effective_weight: f64,
}

/// Apply a soft-probabilistic conjugate update to `cal` weighted by a peer-prediction bonus.
///
/// The peer bonus is clamped to `[-0.5, 0.5]` and mapped to
/// `effective_weight = (1.0 + peer_bonus).max(0.25)`.
/// - When `ground_truth == true`: adds `w * reported_prob` to `alpha_sens` and
///   `w * (1 - reported_prob)` to `beta_sens`.
/// - When `ground_truth == false`: adds `w * (1 - reported_prob)` to `alpha_spec` and
///   `w * reported_prob` to `beta_spec`.
///
/// For crisp `reported_prob` in `{0.0, 1.0}` and `peer_bonus == 0.0`, this reduces
/// identically to `BetaBinomialCalibration::update(reported_prob == 1.0, ground_truth)`.
pub fn update_calibration_with_proper_score(
    cal: &mut BetaBinomialCalibration,
    reported_prob: f64,
    ground_truth: bool,
    peer_bonus: f64,
) -> Result<CalibrationScoreUpdate, EvolverError> {
    validate_positive_finite("alpha_sens", cal.alpha_sens)?;
    validate_positive_finite("beta_sens", cal.beta_sens)?;
    validate_positive_finite("alpha_spec", cal.alpha_spec)?;
    validate_positive_finite("beta_spec", cal.beta_spec)?;
    validate_unit_prob("reported_prob", reported_prob)?;
    if !peer_bonus.is_finite() {
        return Err(EvolverError::InvalidParameter {
            name: "peer_bonus",
            reason: format!("must be finite, got {peer_bonus}"),
        });
    }

    let brier = brier_score(reported_prob, ground_truth)?;
    let lscore = log_score(reported_prob, ground_truth, PROB_EPS)?;
    let clamped_bonus = peer_bonus.clamp(-MAX_CALIBRATION_PEER_BONUS, MAX_CALIBRATION_PEER_BONUS);
    let effective_weight = (1.0 + clamped_bonus).max(MIN_EFFECTIVE_WEIGHT);

    let (alpha_sens_delta, beta_sens_delta, alpha_spec_delta, beta_spec_delta) = if ground_truth {
        (
            effective_weight * reported_prob,
            effective_weight * (1.0 - reported_prob),
            0.0,
            0.0,
        )
    } else {
        (
            0.0,
            0.0,
            effective_weight * (1.0 - reported_prob),
            effective_weight * reported_prob,
        )
    };

    cal.alpha_sens += alpha_sens_delta;
    cal.beta_sens += beta_sens_delta;
    cal.alpha_spec += alpha_spec_delta;
    cal.beta_spec += beta_spec_delta;
    cal.sample_count = cal.sample_count.saturating_add(1);

    Ok(CalibrationScoreUpdate {
        alpha_sens_delta,
        beta_sens_delta,
        alpha_spec_delta,
        beta_spec_delta,
        brier,
        log_score: lscore,
        peer_bonus: clamped_bonus,
        effective_weight,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_close(actual: f64, expected: f64, tol: f64) {
        assert!(
            (actual - expected).abs() <= tol,
            "expected {expected:.12}, got {actual:.12} (diff = {:.3e}, tol = {tol:.3e})",
            (actual - expected).abs()
        );
    }

    fn make_node(id: &str, kind: StageNodeKind, redundant: bool) -> WorkflowStageNode {
        WorkflowStageNode {
            node_id: id.to_string(),
            label: id.to_string(),
            kind,
            role: kind.as_str().to_string(),
            redundant,
        }
    }

    fn sample_dense_workflow() -> WorkflowGraph {
        let nodes = vec![
            make_node("p", StageNodeKind::Planner, false),
            make_node("w1", StageNodeKind::Worker, false),
            make_node("w2", StageNodeKind::Worker, true),
            make_node("v", StageNodeKind::Verifier, false),
            make_node("s", StageNodeKind::Synthesizer, false),
        ];
        let mut edges = Vec::new();
        for i in 0..nodes.len() {
            for j in (i + 1)..nodes.len() {
                edges.push(WorkflowEdge {
                    from: nodes[i].node_id.clone(),
                    to: nodes[j].node_id.clone(),
                });
            }
        }
        WorkflowGraph {
            name: "dense_baseline".to_string(),
            topology: TopologyKind::Dense,
            nodes,
            edges,
        }
    }

    fn sample_chain_workflow() -> WorkflowGraph {
        WorkflowGraph {
            name: "chain_baseline".to_string(),
            topology: TopologyKind::LayeredPipeline,
            nodes: vec![
                make_node("p", StageNodeKind::Planner, false),
                make_node("w1", StageNodeKind::Worker, false),
                make_node("w2", StageNodeKind::Worker, true),
                make_node("v", StageNodeKind::Verifier, false),
                make_node("s", StageNodeKind::Synthesizer, false),
            ],
            edges: vec![
                WorkflowEdge {
                    from: "p".to_string(),
                    to: "w1".to_string(),
                },
                WorkflowEdge {
                    from: "w1".to_string(),
                    to: "w2".to_string(),
                },
                WorkflowEdge {
                    from: "w2".to_string(),
                    to: "v".to_string(),
                },
                WorkflowEdge {
                    from: "v".to_string(),
                    to: "s".to_string(),
                },
            ],
        }
    }

    #[test]
    fn ucb1_unvisited_reward_and_exploration_behavior() {
        let unvisited = ucb1_score(0.2, 10, 0, std::f64::consts::SQRT_2).unwrap();
        assert_eq!(unvisited, f64::INFINITY);

        let high = ucb1_score(0.8, 10, 5, 1.0).unwrap();
        let low = ucb1_score(0.4, 10, 5, 1.0).unwrap();
        assert!(high > low);

        // Low exploration_c favors the higher-mean well-visited arm.
        let arm_a_low_c = ucb1_score(0.80, 102, 100, 0.1).unwrap();
        let arm_b_low_c = ucb1_score(0.60, 102, 2, 0.1).unwrap();
        assert!(arm_a_low_c > arm_b_low_c);

        // High exploration_c flips preference to the under-visited arm.
        let arm_a_high_c = ucb1_score(0.80, 102, 100, 2.0).unwrap();
        let arm_b_high_c = ucb1_score(0.60, 102, 2, 2.0).unwrap();
        assert!(arm_b_high_c > arm_a_high_c);

        // Archive selection explores unvisited nodes first with lowest archive_id tie-break.
        let mut archive =
            WorkflowArchive::new(sample_dense_workflow(), WorkflowArchiveConfig::default())
                .unwrap();
        archive.record_evaluation(0, 0.7, 5000.0, 10000.0).unwrap();
        let c1 = archive
            .mutate_and_expand(
                0,
                MutationOperator::AddCriticRound {
                    after_node_id: "w1".to_string(),
                },
            )
            .unwrap();
        let c2 = archive
            .mutate_and_expand(
                0,
                MutationOperator::AddVerifierGate {
                    after_node_id: "w1".to_string(),
                },
            )
            .unwrap();
        assert_eq!(archive.select_ucb1().unwrap(), c1);
        archive.record_evaluation(c1, 0.8, 6000.0, 12000.0).unwrap();
        assert_eq!(archive.select_ucb1().unwrap(), c2);
    }

    #[test]
    fn mcts_backpropagation_updates_ancestors_and_running_metrics() {
        let mut archive =
            WorkflowArchive::new(sample_chain_workflow(), WorkflowArchiveConfig::default())
                .unwrap();
        let child = archive
            .mutate_and_expand(
                0,
                MutationOperator::AddCriticRound {
                    after_node_id: "w1".to_string(),
                },
            )
            .unwrap();
        let grandchild = archive
            .mutate_and_expand(
                child,
                MutationOperator::AddVerifierGate {
                    after_node_id: "w2".to_string(),
                },
            )
            .unwrap();

        let r1 = archive
            .record_evaluation(grandchild, 0.9, 5000.0, 15000.0)
            .unwrap();
        assert_close(r1, 0.775, 1e-12);
        assert_eq!(archive.get(0).unwrap().visits, 1);
        assert_eq!(archive.get(child).unwrap().visits, 1);
        assert_eq!(archive.get(grandchild).unwrap().visits, 1);
        assert_eq!(archive.get(0).unwrap().metrics.samples, 0);
        assert_eq!(archive.get(child).unwrap().metrics.samples, 0);
        assert_eq!(archive.get(grandchild).unwrap().metrics.samples, 1);

        let r2 = archive
            .record_evaluation(child, 0.6, 10000.0, 30000.0)
            .unwrap();
        assert_close(r2, 0.35, 1e-12);
        assert_eq!(archive.get(0).unwrap().visits, 2);
        assert_close(archive.get(0).unwrap().total_reward, 1.125, 1e-12);
        assert_eq!(archive.get(child).unwrap().visits, 2);
        assert_close(archive.get(child).unwrap().mean_reward(), 0.5625, 1e-12);
        assert_eq!(archive.get(grandchild).unwrap().visits, 1);

        let r3 = archive
            .record_evaluation(grandchild, 0.7, 3000.0, 9000.0)
            .unwrap();
        assert_close(r3, 0.625, 1e-12);

        let g = archive.get(grandchild).unwrap();
        assert_eq!(g.visits, 2);
        assert_close(g.total_reward, 1.4, 1e-12);
        assert_close(g.mean_reward(), 0.7, 1e-12);
        assert_eq!(g.metrics.samples, 2);
        assert_close(g.metrics.pass_rate, 0.8, 1e-12);
        assert_close(g.metrics.avg_tokens, 4000.0, 1e-12);
        assert_close(g.metrics.avg_latency_ms, 12000.0, 1e-12);

        assert_eq!(archive.get(0).unwrap().visits, 3);
        assert_close(archive.get(0).unwrap().total_reward, 1.75, 1e-12);
        assert_eq!(archive.get(child).unwrap().visits, 3);
        assert_close(archive.get(child).unwrap().total_reward, 1.75, 1e-12);
    }

    #[test]
    fn mutation_operators_and_edge_rewiring_succeed() {
        let mut archive =
            WorkflowArchive::new(sample_chain_workflow(), WorkflowArchiveConfig::default())
                .unwrap();

        let with_critic = archive
            .mutate_and_expand(
                0,
                MutationOperator::AddCriticRound {
                    after_node_id: "w1".to_string(),
                },
            )
            .unwrap();
        let cg = &archive.get(with_critic).unwrap().graph;
        assert_eq!(cg.critic_count(), 1);
        assert!(cg.edges.iter().any(|e| e.from == "w1" && e.to == "critic_1"));
        assert!(cg.edges.iter().any(|e| e.from == "critic_1" && e.to == "w2"));

        let with_verifier = archive
            .mutate_and_expand(
                with_critic,
                MutationOperator::AddVerifierGate {
                    after_node_id: "w2".to_string(),
                },
            )
            .unwrap();
        let vg = &archive.get(with_verifier).unwrap().graph;
        assert_eq!(vg.verifier_count(), 2);
        assert!(
            vg.edges
                .iter()
                .any(|e| e.from == "w2" && e.to.starts_with("verifier_"))
        );

        let pruned = archive
            .mutate_and_expand(
                0,
                MutationOperator::PruneRedundantNode {
                    node_id: "w2".to_string(),
                },
            )
            .unwrap();
        let pg = &archive.get(pruned).unwrap().graph;
        assert_eq!(pg.nodes.len(), 4);
        assert!(!pg.nodes.iter().any(|n| n.node_id == "w2"));
        assert!(pg.edges.iter().any(|e| e.from == "w1" && e.to == "v"));

        // Topology switching on a dense workflow.
        let mut dense_archive =
            WorkflowArchive::new(sample_dense_workflow(), WorkflowArchiveConfig::default())
                .unwrap();
        let hub_id = dense_archive
            .mutate_and_expand(
                0,
                MutationOperator::SwitchSparseTopology {
                    target: TopologyKind::HubAndSpoke,
                },
            )
            .unwrap();
        let hub_graph = &dense_archive.get(hub_id).unwrap().graph;
        assert_eq!(hub_graph.topology, TopologyKind::HubAndSpoke);
        assert_eq!(hub_graph.edges.len(), 4);
        assert!(hub_graph.edges.iter().all(|e| e.from == "p"));

        let layered_id = dense_archive
            .mutate_and_expand(
                0,
                MutationOperator::SwitchSparseTopology {
                    target: TopologyKind::LayeredPipeline,
                },
            )
            .unwrap();
        let layered_graph = &dense_archive.get(layered_id).unwrap().graph;
        assert_eq!(layered_graph.topology, TopologyKind::LayeredPipeline);
        assert_eq!(layered_graph.edges.len(), 5);

        // SparseDag uses fewer edges than LayeredPipeline on multi-node adjacent layers.
        let multi_layer = WorkflowGraph {
            name: "multi_layer".to_string(),
            topology: TopologyKind::Dense,
            nodes: vec![
                make_node("w1", StageNodeKind::Worker, false),
                make_node("w2", StageNodeKind::Worker, true),
                make_node("c1", StageNodeKind::Critic, true),
                make_node("c2", StageNodeKind::Critic, true),
            ],
            edges: vec![],
        };
        let mut multi_archive =
            WorkflowArchive::new(multi_layer, WorkflowArchiveConfig::default()).unwrap();
        let sparse_id = multi_archive
            .mutate_and_expand(
                0,
                MutationOperator::SwitchSparseTopology {
                    target: TopologyKind::SparseDag,
                },
            )
            .unwrap();
        let full_id = multi_archive
            .mutate_and_expand(
                0,
                MutationOperator::SwitchSparseTopology {
                    target: TopologyKind::LayeredPipeline,
                },
            )
            .unwrap();
        assert_eq!(multi_archive.get(sparse_id).unwrap().graph.edges.len(), 2);
        assert_eq!(multi_archive.get(full_id).unwrap().graph.edges.len(), 4);
    }

    #[test]
    fn mutation_safety_caps_return_unsafe_mutation() {
        let cfg = WorkflowArchiveConfig {
            max_critic_rounds: 1,
            max_verifier_gates: 1,
            min_nodes: 5,
            ..WorkflowArchiveConfig::default()
        };
        let mut archive = WorkflowArchive::new(sample_chain_workflow(), cfg).unwrap();

        let c1 = archive
            .mutate_and_expand(
                0,
                MutationOperator::AddCriticRound {
                    after_node_id: "w1".to_string(),
                },
            )
            .unwrap();
        let err = archive
            .mutate_and_expand(
                c1,
                MutationOperator::AddCriticRound {
                    after_node_id: "w1".to_string(),
                },
            )
            .unwrap_err();
        assert!(matches!(err, EvolverError::UnsafeMutation(_)));

        let err = archive
            .mutate_and_expand(
                0,
                MutationOperator::AddVerifierGate {
                    after_node_id: "w1".to_string(),
                },
            )
            .unwrap_err();
        assert!(matches!(err, EvolverError::UnsafeMutation(_)));

        let err = archive
            .mutate_and_expand(
                0,
                MutationOperator::PruneRedundantNode {
                    node_id: "w2".to_string(),
                },
            )
            .unwrap_err();
        assert!(matches!(err, EvolverError::UnsafeMutation(_)));

        // Non-redundant prune refused even when min_nodes allows shrinking.
        let mut loose =
            WorkflowArchive::new(sample_chain_workflow(), WorkflowArchiveConfig::default())
                .unwrap();
        let err = loose
            .mutate_and_expand(
                0,
                MutationOperator::PruneRedundantNode {
                    node_id: "w1".to_string(),
                },
            )
            .unwrap_err();
        assert!(matches!(err, EvolverError::UnsafeMutation(_)));

        // Dense target and no-op topology switch refused.
        let err = loose
            .mutate_and_expand(
                0,
                MutationOperator::SwitchSparseTopology {
                    target: TopologyKind::Dense,
                },
            )
            .unwrap_err();
        assert!(matches!(err, EvolverError::UnsafeMutation(_)));
        let err = loose
            .mutate_and_expand(
                0,
                MutationOperator::SwitchSparseTopology {
                    target: TopologyKind::LayeredPipeline,
                },
            )
            .unwrap_err();
        assert!(matches!(err, EvolverError::UnsafeMutation(_)));

        // Last worker and last verifier cannot be pruned even if marked redundant.
        let fragile = WorkflowGraph {
            name: "fragile".to_string(),
            topology: TopologyKind::LayeredPipeline,
            nodes: vec![
                make_node("w1", StageNodeKind::Worker, true),
                make_node("v1", StageNodeKind::Verifier, true),
                make_node("s1", StageNodeKind::Synthesizer, false),
            ],
            edges: vec![
                WorkflowEdge {
                    from: "w1".to_string(),
                    to: "v1".to_string(),
                },
                WorkflowEdge {
                    from: "v1".to_string(),
                    to: "s1".to_string(),
                },
            ],
        };
        let mut fragile_archive =
            WorkflowArchive::new(fragile, WorkflowArchiveConfig::default()).unwrap();
        let err_worker = fragile_archive
            .mutate_and_expand(
                0,
                MutationOperator::PruneRedundantNode {
                    node_id: "w1".to_string(),
                },
            )
            .unwrap_err();
        assert!(matches!(err_worker, EvolverError::UnsafeMutation(_)));
        let err_verifier = fragile_archive
            .mutate_and_expand(
                0,
                MutationOperator::PruneRedundantNode {
                    node_id: "v1".to_string(),
                },
            )
            .unwrap_err();
        assert!(matches!(err_verifier, EvolverError::UnsafeMutation(_)));
    }

    #[test]
    fn pareto_frontier_filters_dominated_and_unevaluated_nodes() {
        let mut archive =
            WorkflowArchive::new(sample_chain_workflow(), WorkflowArchiveConfig::default())
                .unwrap();
        let mut ids = vec![0];
        for _ in 0..5 {
            let id = archive
                .mutate_and_expand(
                    0,
                    MutationOperator::AddCriticRound {
                        after_node_id: "w1".to_string(),
                    },
                )
                .unwrap();
            ids.push(id);
        }

        // Leave node 0 unevaluated.
        archive
            .record_evaluation(ids[1], 0.80, 5000.0, 10000.0)
            .unwrap();
        archive
            .record_evaluation(ids[2], 0.75, 6000.0, 12000.0)
            .unwrap();
        archive
            .record_evaluation(ids[3], 0.80, 5000.0, 15000.0)
            .unwrap();
        archive
            .record_evaluation(ids[4], 0.92, 9000.0, 18000.0)
            .unwrap();
        archive
            .record_evaluation(ids[5], 0.70, 2000.0, 11000.0)
            .unwrap();

        let frontier_ids: Vec<u64> = archive
            .pareto_frontier()
            .into_iter()
            .map(|n| n.archive_id)
            .collect();
        assert_eq!(frontier_ids, vec![ids[1], ids[4], ids[5]]);
    }

    #[test]
    fn brier_and_log_scores_are_analytically_strictly_proper() {
        for &q in &[0.2, 0.7, 0.85] {
            let overconfident = if q >= 0.5 { 0.99 } else { 0.01 };
            let hedged = 0.5;

            let expected_brier = |p: f64| {
                q * brier_score(p, true).unwrap() + (1.0 - q) * brier_score(p, false).unwrap()
            };
            let expected_log = |p: f64| {
                q * log_score(p, true, PROB_EPS).unwrap()
                    + (1.0 - q) * log_score(p, false, PROB_EPS).unwrap()
            };

            assert!(expected_brier(q) < expected_brier(overconfident));
            assert!(expected_brier(q) < expected_brier(hedged));
            assert!(expected_log(q) > expected_log(overconfident));
            assert!(expected_log(q) > expected_log(hedged));
        }

        assert_close(
            brier_skill_reward(0.8, true).unwrap(),
            1.0 - brier_score(0.8, true).unwrap(),
            1e-12,
        );
    }

    #[test]
    fn peer_prediction_bonus_blocks_flat_collusion_and_rewards_accuracy() {
        let flat = vec![
            PeerReport {
                agent_id: "a".to_string(),
                reported_prob: 0.7,
                predicted_peer_mean: 0.2,
            },
            PeerReport {
                agent_id: "b".to_string(),
                reported_prob: 0.7,
                predicted_peer_mean: 0.9,
            },
            PeerReport {
                agent_id: "c".to_string(),
                reported_prob: 0.7,
                predicted_peer_mean: 0.7,
            },
        ];
        let flat_scores = peer_prediction_bonus(&flat, PROB_EPS).unwrap();
        for score in flat_scores {
            assert_eq!(score.information_score, 0.0);
            assert_eq!(score.prediction_score, 0.0);
            assert_eq!(score.total_bonus, 0.0);
        }

        let single = peer_prediction_bonus(&flat[..1], PROB_EPS).unwrap();
        assert_eq!(single.len(), 1);
        assert_eq!(single[0].total_bonus, 0.0);

        let diverse = vec![
            PeerReport {
                agent_id: "accurate_informative".to_string(),
                reported_prob: 0.85,
                predicted_peer_mean: 0.65,
            },
            PeerReport {
                agent_id: "bad_predictor".to_string(),
                reported_prob: 0.60,
                predicted_peer_mean: 0.10,
            },
            PeerReport {
                agent_id: "moderate".to_string(),
                reported_prob: 0.70,
                predicted_peer_mean: 0.725,
            },
        ];
        let scores = peer_prediction_bonus(&diverse, PROB_EPS).unwrap();
        let a = &scores[0];
        let b = &scores[1];
        let c = &scores[2];

        assert!(a.information_score > 0.0);
        assert_close(a.prediction_score, 0.0, 1e-12);
        assert!(a.total_bonus > 0.0);
        assert_close(b.prediction_score, -0.455625, 1e-12);
        assert!(b.total_bonus < 0.0);
        assert_close(c.prediction_score, 0.0, 1e-12);
        assert!(a.information_score > c.information_score);
        assert!(a.total_bonus > b.total_bonus);
        assert!(a.prediction_score > b.prediction_score);
    }

    #[test]
    fn calibration_update_matches_crisp_update_and_handles_fractional_probs() {
        for &(predicted, truth) in &[(true, true), (false, true), (false, false), (true, false)] {
            let mut expected = BetaBinomialCalibration::weakly_informative();
            let mut actual = expected;
            expected.update(predicted, truth);
            let prob = if predicted { 1.0 } else { 0.0 };
            let update = update_calibration_with_proper_score(&mut actual, prob, truth, 0.0)
                .unwrap();
            assert_eq!(actual, expected);
            assert_close(update.effective_weight, 1.0, 1e-12);
            assert_close(update.peer_bonus, 0.0, 1e-12);
        }

        let mut cal = BetaBinomialCalibration::weakly_informative();
        let upd_pos = update_calibration_with_proper_score(&mut cal, 0.8, true, 0.25).unwrap();
        assert_close(upd_pos.effective_weight, 1.25, 1e-12);
        assert_close(upd_pos.alpha_sens_delta, 1.0, 1e-12);
        assert_close(upd_pos.beta_sens_delta, 0.25, 1e-12);
        assert_close(upd_pos.alpha_spec_delta, 0.0, 1e-12);
        assert_close(upd_pos.beta_spec_delta, 0.0, 1e-12);
        assert_close(cal.alpha_sens, 3.0, 1e-12);
        assert_close(cal.beta_sens, 1.25, 1e-12);
        assert_eq!(cal.sample_count, 1);

        let upd_neg = update_calibration_with_proper_score(&mut cal, 0.2, false, -0.9).unwrap();
        assert_close(upd_neg.peer_bonus, -0.5, 1e-12);
        assert_close(upd_neg.effective_weight, 0.5, 1e-12);
        assert_close(upd_neg.alpha_spec_delta, 0.4, 1e-12);
        assert_close(upd_neg.beta_spec_delta, 0.1, 1e-12);
        assert_close(cal.alpha_spec, 2.4, 1e-12);
        assert_close(cal.beta_spec, 1.1, 1e-12);
        assert_eq!(cal.sample_count, 2);
        assert!(cal.alpha_sens > 0.0 && cal.beta_sens > 0.0);
        assert!(cal.alpha_spec > 0.0 && cal.beta_spec > 0.0);
    }
}
