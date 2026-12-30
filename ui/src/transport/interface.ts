import type {
  ApproveStageGateResponse,
  ControlAction,
  ControlResponse,
  EventsResponse,
  MemorySearchOptions,
  SkillCatalogPage,
  SkillSearchOptions,
  SwarmSnapshotResponse,
  SwarmSummary,
} from '../types/api';
import type {
  AgentLeaderboardEntry,
  EventEnvelope,
  EventSeq,
  MemoryEntry,
  ProviderQuota,
  SkillCatalogEntry,
  SwarmId,
  SwarmV2Bundle,
  SystemResources,
} from '../types/domain';
import type { McpHostContext } from '../types/mcp-app';

export type TransportSurface = 'web' | 'mcp-app';

export type ConnectionState =
  | 'connecting'
  | 'connected'
  | 'snapshot'
  | 'catching_up'
  | 'reconnecting'
  | 'degraded_polling'
  | 'disconnected';

export type Unsubscribe = () => void;

export interface TransportHandlers {
  onStateChange(state: ConnectionState, detail?: string): void;
  onEvents(events: EventEnvelope[]): void;
  onSnapshot?(snapshot: SwarmSnapshotResponse): void;
  onSnapshotRefreshRequired(reason: string): void;
  onHostContextChange?(ctx: McpHostContext): void;
  onSwarmHint?(swarmId: SwarmId): void;
  onError(error: Error): void;
}

export interface SwarmTransport {
  readonly surface: TransportSurface;
  listSwarms(): Promise<SwarmSummary[]>;
  getSnapshot(swarmId: SwarmId): Promise<SwarmSnapshotResponse>;
  getEvents(swarmId: SwarmId, sinceSeq: EventSeq): Promise<EventsResponse>;
  sendControl(
    swarmId: SwarmId,
    action: ControlAction,
    clientRequestId?: string,
  ): Promise<ControlResponse>;
  getV2Bundle(swarmId: SwarmId): Promise<SwarmV2Bundle | null>;
  approveStageGate(
    swarmId: SwarmId,
    gateId: string,
    notes?: string,
  ): Promise<ApproveStageGateResponse>;
  searchMemory(query: string, opts?: MemorySearchOptions): Promise<MemoryEntry[]>;
  searchSkills(query: string): Promise<SkillCatalogEntry[]>;
  searchSkillsPage?(query: string, opts?: SkillSearchOptions): Promise<SkillCatalogPage>;
  listQuotas(): Promise<ProviderQuota[]>;
  getSystemResources(): Promise<SystemResources | null>;
  getLeaderboard?(domain?: string): Promise<AgentLeaderboardEntry[]>;
  getArtifactFileUrl?(artifactId: string): string;
  subscribe(swarmId: SwarmId, sinceSeq: EventSeq, handlers: TransportHandlers): Unsubscribe;
  openExternalLink(url: string): Promise<void>;
  notifySizeChanged?(heightPx: number): void;
  dispose(): void;
}
