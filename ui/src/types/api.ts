import type {
  BoardPost,
  EventEnvelope,
  EventSeq,
  Member,
  MemoryEntry,
  MemoryTier,
  PostKind,
  ProviderQuota,
  SkillCatalogEntry,
  StageGate,
  StageGateStatus,
  Swarm,
  SwarmId,
  SwarmStats,
  Task,
  TaskDependency,
  TaskId,
  TaskStatus,
} from './domain';

export interface SwarmSummary {
  swarm: Swarm;
  stats: SwarmStats;
}

export interface ListSwarmsResponse {
  swarms: SwarmSummary[];
}

export interface SwarmSnapshotResponse {
  swarm: Swarm;
  stats: SwarmStats;
  members: Member[];
  posts: BoardPost[];
  tasks: Task[];
  task_dependencies: TaskDependency[];
  events: EventEnvelope[];
  latest_event_seq: EventSeq;
}

export interface EventsResponse {
  swarm_id: SwarmId;
  since_seq: EventSeq;
  latest_event_seq: EventSeq;
  events: EventEnvelope[];
}

export type ControlAction =
  | { type: 'pause'; reason?: string }
  | { type: 'resume' }
  | { type: 'complete'; summary?: string }
  | { type: 'close'; reason?: string }
  | {
      type: 'user_post';
      body: string;
      kind?: PostKind;
      task_id?: TaskId;
      reply_to_seq?: number;
    }
  | {
      type: 'kill_member';
      name: string;
      reason?: string;
      worktree_landed?: boolean;
      force?: boolean;
    }
  | {
      type: 'switch_model';
      name: string;
      provider?: string;
      model: string;
      model_options?: Record<string, unknown>;
    }
  | {
      type: 'update_task';
      task_id: TaskId;
      status?: TaskStatus;
      owner?: string;
      reviewer?: string;
      result_summary?: string;
      blocked_reason?: string;
    };

export interface ControlRequestBody {
  client_request_id?: string;
  action: ControlAction;
}

export interface ControlResponse {
  ok?: boolean;
  latest_event_seq?: EventSeq;
  message?: string;
  [key: string]: unknown;
}

export type WsServerMessage =
  | { type: 'event'; event: EventEnvelope }
  | { type: 'ping'; ts: string };

export type WsClientMessage = { type: 'pong' };

export interface ApproveStageGateRequest {
  status: StageGateStatus;
  notes?: string;
}

export interface ApproveStageGateResponse {
  ok?: boolean;
  gate?: StageGate;
  stage_gate?: StageGate;
  message?: string;
  [key: string]: unknown;
}

export interface MemorySearchOptions {
  repo_scope?: string;
  tier?: MemoryTier;
  limit?: number;
}

export interface SkillSearchOptions {
  domain?: string;
  limit?: number;
  offset?: number;
}

export interface SkillCatalogPage {
  skills: SkillCatalogEntry[];
  next_offset: number | null;
}

export type MemorySearchResponse = MemoryEntry[] | { memories: MemoryEntry[] };
export type SkillsSearchResponse =
  | SkillCatalogEntry[]
  | { skills: SkillCatalogEntry[]; next_offset?: number | null };
export type QuotasListResponse = ProviderQuota[] | { quotas: ProviderQuota[] };
