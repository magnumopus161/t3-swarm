import type { StageGate, SwarmV2Bundle, Task } from '../../types/domain';
import { buildGateDossier } from '../../utils/evidence';
import { stageGateStatusColorVar } from '../../utils/format';
import { TaskStatusBadge } from '../Shared/Badges';
import shared from '../../styles/app.module.css';
import styles from './Factory.module.css';

interface Props {
  bundle: SwarmV2Bundle | null;
  loading: boolean;
  error: string | null;
  tasks?: Task[];
  onOpenTask?: (id: string) => void;
  onOpenStageGates?: () => void;
}

export function DeliveryPipeline({ bundle, loading, error, tasks, onOpenTask, onOpenStageGates }: Props) {
  const gates = !error ? bundle?.stage_gates : undefined;
  const tasksByStage = new Map<string, Task[]>();
  const unmatched: Task[] = [];
  const stageKeys = new Set(gates?.map((gate) => gate.stage));

  for (const task of tasks ?? []) {
    const stage = task.stage;
    if (!stage || !stageKeys.has(stage)) {
      unmatched.push(task);
      continue;
    }
    const group = tasksByStage.get(stage) ?? [];
    group.push(task);
    tasksByStage.set(stage, group);
  }

  const artifacts = bundle?.artifacts ?? [];
  const awaitingHuman = (gate: StageGate) =>
    gate.requires_human_approval && !gate.approved_by_human && gate.status !== 'passed' && gate.status !== 'waived';

  function taskList(items: Task[]) {
    return (
      <ul class={styles.pipelineTaskList}>
        {items.map((task) => (
          <li key={task.task_id}>
            {onOpenTask ? (
              <button type="button" class={styles.pipelineTaskButton} onClick={() => onOpenTask(task.task_id)}>
                {task.title}
              </button>
            ) : <span>{task.title}</span>}
            <TaskStatusBadge status={task.status} />
            {task.blocked_reason && <small class={styles.pipelineTaskReason}>{task.blocked_reason}</small>}
          </li>
        ))}
      </ul>
    );
  }

  return (
    <section class={styles.section} aria-label="Delivery pipeline" aria-busy={loading}>
      <div class={styles.sectionHead}>
        <h3 class={styles.sectionTitle}>Delivery pipeline</h3>
        {onOpenStageGates && !!gates?.length && (
          <button type="button" class={shared.btn} disabled={loading} onClick={onOpenStageGates}>Open Stage Gates</button>
        )}
      </div>
      <div class={styles.sectionBody}>
        {!gates ? (
          <p class={styles.pipelineNote} role="status">
            {loading ? 'Loading pipeline…' : 'Pipeline status is unavailable. Refresh to check again.'}
          </p>
        ) : gates.length === 0 ? (
          <p class={styles.pipelineNote}>No pipeline is configured. Initialize one with <code>swarm_factory_init</code> to track delivery through stage gates.</p>
        ) : (
          <>
            <p class={styles.pipelineNote}>
              {gates.filter((gate) => gate.status === 'passed').length} of {gates.length} gates passed
              {gates.some(awaitingHuman) && ' · Human approval required'}
              {loading && ' · Refreshing status'}
            </p>
            <ol class={styles.pipelineStages}>
              {gates.map((gate) => {
                const stageTasks = tasksByStage.get(gate.stage);
                const gateDossier = buildGateDossier(gate, artifacts, stageTasks ?? []);
                const hasHowToTest =
                  Boolean(gateDossier.howToTest) && gateDossier.howToTest !== gate.required_cmd;
                return (
                  <li key={gate.gate_id} class={styles.pipelineStage}>
                    <div class={styles.pipelineStageHead}>
                      <h4>{gate.name}</h4>
                      <span class={shared.badge} style={{ color: stageGateStatusColorVar(gate.status) }}>{gate.status}</span>
                    </div>
                    {awaitingHuman(gate) && <p class={styles.pipelineNote}>Awaiting human approval</p>}
                    {gate.notes && <p class={styles.pipelineNote}>{gate.notes}</p>}
                    {(gate.evidence_artifact_id || gateDossier.hasBeforeAfter) && (
                      <div class={styles.pipelineEvidenceRow}>
                        <span class={styles.pipelineNote}>
                          Evidence · {gateDossier.linkedArtifact?.title ?? gate.evidence_artifact_id ?? 'Visual'}
                        </span>
                        {gateDossier.linkedArtifact && (
                          <span class={styles.evidenceChip}>{gateDossier.linkedArtifact.kind}</span>
                        )}
                        {gateDossier.hasBeforeAfter && (
                          <span class={styles.pipelinePill}>Before/After</span>
                        )}
                      </div>
                    )}
                    {gate.required_cmd && (
                      <div class={styles.pipelineHowTo}>
                        {gateDossier.howToTest === gate.required_cmd && <strong>How to Test</strong>}
                        <code class={styles.pipelineCommand}>{gate.required_cmd}</code>
                      </div>
                    )}
                    {hasHowToTest && (
                      <div class={styles.pipelineHowTo}>
                        <strong>How to Test</strong>
                        <code class={styles.pipelineCommand}>{gateDossier.howToTest}</code>
                      </div>
                    )}
                    {stageTasks && taskList(stageTasks)}
                  </li>
                );
              })}
            </ol>
          </>
        )}
        {unmatched.length > 0 && (
          <details>
            <summary>{gates?.length ? 'Tasks outside pipeline stages' : 'Swarm tasks'} ({unmatched.length})</summary>
            {taskList(unmatched)}
          </details>
        )}
      </div>
    </section>
  );
}
