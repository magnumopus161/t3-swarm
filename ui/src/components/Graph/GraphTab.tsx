import type { EventEnvelope, EventSeq, MemberName, PostSeq, TaskId } from '../../types/domain';
import type { ReplayState } from '../../state/replay-engine';
import type { PlaybackSpeed } from '../../state/replay-controller';
import { SwarmGraphCanvas } from './SwarmGraphCanvas';
import { ReplayScrubber } from './ReplayScrubber';
import { GraphInspectorDrawer } from './GraphInspectorDrawer';
import styles from '../../styles/app.module.css';

export interface GraphTabProps {
  replayState: ReplayState;
  events: EventEnvelope[];
  latestEventSeq: EventSeq;
  mode: 'live' | 'replay';
  replaySeq: EventSeq;
  isPlaying: boolean;
  playbackSpeed: PlaybackSpeed;
  selectedNodeName: MemberName | null;
  selectedEdgeId: string | null;
  onSelectNode(name: MemberName | null): void;
  onSelectEdge(edgeId: string | null): void;
  onTogglePlay(): void;
  onStepBack(): void;
  onStepForward(): void;
  onScrub(seq: EventSeq): void;
  onSpeedChange(speed: PlaybackSpeed): void;
  onGoLive(): void;
  onOpenBoard(filter: { from?: string; to?: string; taskId?: TaskId }, postSeq?: PostSeq): void;
  onOpenTask(taskId: TaskId): void;
  onOpenThreadLink(url: string): Promise<void>;
}

export function GraphTab({
  replayState,
  events,
  latestEventSeq,
  mode,
  replaySeq,
  isPlaying,
  playbackSpeed,
  selectedNodeName,
  selectedEdgeId,
  onSelectNode,
  onSelectEdge,
  onTogglePlay,
  onStepBack,
  onStepForward,
  onScrub,
  onSpeedChange,
  onGoLive,
  onOpenBoard,
  onOpenTask,
  onOpenThreadLink,
}: GraphTabProps) {
  return (
    <div class={styles.graphTab}>
      <ReplayScrubber
        events={events}
        latestEventSeq={latestEventSeq}
        mode={mode}
        replaySeq={replaySeq}
        isPlaying={isPlaying}
        playbackSpeed={playbackSpeed}
        onTogglePlay={onTogglePlay}
        onStepBack={onStepBack}
        onStepForward={onStepForward}
        onScrub={onScrub}
        onSpeedChange={onSpeedChange}
        onGoLive={onGoLive}
      />

      <div class={styles.graphSplit}>
        <SwarmGraphCanvas
          replayState={replayState}
          selectedNodeName={selectedNodeName}
          selectedEdgeId={selectedEdgeId}
          onSelectNode={onSelectNode}
          onSelectEdge={onSelectEdge}
        />
        <GraphInspectorDrawer
          replayState={replayState}
          selectedNodeName={selectedNodeName}
          selectedEdgeId={selectedEdgeId}
          onClose={() => {
            onSelectNode(null);
            onSelectEdge(null);
          }}
          onSelectNode={(name) => {
            onSelectEdge(null);
            onSelectNode(name);
          }}
          onOpenBoard={onOpenBoard}
          onOpenTask={onOpenTask}
          onOpenThreadLink={onOpenThreadLink}
        />
      </div>
    </div>
  );
}
