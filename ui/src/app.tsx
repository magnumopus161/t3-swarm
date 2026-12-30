import { Button } from './components/controls/Button';
import { Badge } from './components/controls/Badge';
import { Factory, LayoutDashboard, MessagesSquare, Users, Network, RefreshCw, SunMoon } from 'lucide-preact';
import { useEffect, useRef } from 'preact/hooks';
import {
  activeStats,
  activeSwarmId,
  activeTab,
  approveStageGate,
  approveGateError,
  approvingGateId,
  boardFilter,
  boardFollow,
  clearBoardFilter,
  connectionState,
  controlBusy,
  cycleTheme,
  errorMessage,
  events,
  focusMemberOnGraph,
  getArtifactFileUrl,
  getLeaderboard,
  getSystemResources,
  highlightedPostSeq,
  isPlaying,
  jumpToBoard,
  jumpToMembersFilter,
  jumpToTaskOverview,
  lastReadPostBySwarm,
  latestEventSeq,
  listQuotas,
  loading,
  markBoardReadUpTo,
  memberFilterGroup,
  mode,
  notifyHostSize,
  openExternalLink,
  playbackSpeed,
  refreshSwarmSnapshot,
  refreshV2Bundle,
  replayController,
  replaySeq,
  replayState,
  searchMemory,
  searchSkills,
  searchSkillsPage,
  selectedEdgeId,
  selectedNodeName,
  selectedTaskId,
  selectSwarm,
  sendControlAction,
  swarms,
  taskStatusFilter,
  taskViewMode,
  themePreference,
  unreadBoardCount,
  updateBoardFilter,
  v2Bundle,
  v2Error,
  v2Loading,
  type ActiveTab,
} from './state/store';
import { GlobalHeader } from './components/Header/GlobalHeader';
import { OverviewTab } from './components/Overview/OverviewTab';
import { BoardTab } from './components/Board/BoardTab';
import { MembersTab } from './components/Members/MembersTab';
import { GraphTab } from './components/Graph/GraphTab';
import { FactoryTab } from './components/Factory/FactoryTab';
import { BeeAvatar } from './components/Shared/BeeAvatar';
import styles from './styles/app.module.css';

const sectionIcons = {
  overview: LayoutDashboard,
  board: MessagesSquare,
  members: Users,
  graph: Network,
  factory: Factory,
};

function readSection() {
  const section = new URLSearchParams(window.location.search).get('tab');
  if (section && Object.hasOwn(sectionIcons, section)) activeTab.value = section as ActiveTab;
  else if (!section) activeTab.value = 'overview';
}

export function App() {
  useEffect(() => {
    if (new URLSearchParams(window.location.search).has('tab')) readSection();
    window.addEventListener('popstate', readSection);
    return () => window.removeEventListener('popstate', readSection);
  }, []);

  useEffect(() => {
    const url = new URL(window.location.href);
    const section = activeTab.value;
    if ((url.searchParams.get('tab') ?? 'overview') === section) return;
    url.searchParams.set('tab', section);
    try {
      window.history.replaceState(window.history.state, '', url);
    } catch {
      // Embedded dashboards may have an opaque origin.
    }
  }, [activeTab.value]);

  const shellRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    const el = shellRef.current;
    if (!el || typeof ResizeObserver === 'undefined') return;
    const ro = new ResizeObserver((entries) => {
      for (const entry of entries) {
        notifyHostSize(entry.contentRect.height);
      }
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const rs = replayState.value;
  const swarm = rs.swarm;
  const stats = activeStats.value;
  const memberList = Object.values(rs.members).map((e) => e.member);
  const taskList = Object.values(rs.tasks);
  const hasUnlanded = memberList.some((m) => m.has_unlanded_changes && m.state !== 'killed');
  const tab = activeTab.value;
  const isReplay = mode.value === 'replay';
  const focusStageGates = useRef(false);
  useEffect(() => {
    if (tab !== 'overview' || !focusStageGates.current) return;
    focusStageGates.current = false;
    const target = document.getElementById('stage-gates');
    target?.focus();
    target?.scrollIntoView({ block: 'start' });
  }, [tab]);
  const sid = activeSwarmId.value;
  const lastRead = sid ? (lastReadPostBySwarm.value[sid] ?? 0) : 0;
  const unread = unreadBoardCount.value;
  const bundle = v2Bundle.value;
  const factoryBadge =
    (bundle?.critiques.filter((c) => c.stance === 'critique' && c.status === 'open').length ?? 0) +
    (bundle?.stage_gates.filter(
      (g) => g.requires_human_approval && !g.approved_by_human && g.status !== 'passed' && g.status !== 'waived',
    ).length ?? 0);

  const tabs: Array<{ key: ActiveTab; label: string; badge?: number; unread?: boolean }> = [
    { key: 'overview', label: 'Overview', badge: taskList.length || undefined },
    {
      key: 'board',
      label: 'Board',
      badge: unread > 0 ? unread : rs.posts.length || undefined,
      unread: unread > 0,
    },
    { key: 'members', label: 'Members', badge: memberList.length || undefined },
    { key: 'graph', label: 'Graph' },
    { key: 'factory', label: 'Factory', badge: factoryBadge || undefined },
  ];

  return (
    <div ref={shellRef} class={styles.shell}>
      <GlobalHeader
        swarms={swarms.value}
        activeSwarm={swarm}
        stats={stats}
        mode={mode.value}
        replaySeq={replaySeq.value}
        latestEventSeq={latestEventSeq.value}
        connectionState={connectionState.value}
        hasUnlandedMembers={hasUnlanded}
        busy={controlBusy.value}
        onSelectSwarm={(id) => void selectSwarm(id)}
        onExitReplay={() => replayController.goLive()}
        onJumpToMembersFilter={jumpToMembersFilter}
        onControlAction={sendControlAction}
      />

      <nav class={styles.tabBar} aria-label="Dashboard sections">
        {tabs.map((t) => (
          <Button
            variant="ghost"
            size="plain"
            key={t.key}
            type="button"
            className={`${styles.tabBtn} ${tab === t.key ? styles.tabBtnActive : ''}`}
            aria-current={tab === t.key ? 'page' : undefined}
            onClick={() => {
              activeTab.value = t.key;
            }}
          >
            {(() => {
              const Icon = sectionIcons[t.key];
              return <Icon size={16} aria-hidden="true" />;
            })()}
            <span>{t.label}</span>
            {t.badge !== undefined && (
              <Badge variant={t.unread ? 'default' : 'secondary'} className={`${styles.tabCount} ${t.unread ? styles.tabCountUnread : ''}`}>
                {t.badge}
                {t.unread && <span class="sr-only"> unread</span>}
              </Badge>
            )}
          </Button>
        ))}

        <div class={styles.tabSpacer} />

        {connectionState.value === 'snapshot' && (
          <Button
            variant="ghost"
            size="icon"
            disabled={loading.value}
            onClick={() => void refreshSwarmSnapshot()}
            title="Refresh swarm snapshot"
            aria-label="Refresh swarm snapshot"
          >
            <RefreshCw aria-hidden="true" size={15} />
          </Button>
        )}


        <Button
          variant="ghost"
          size="icon"
          onClick={cycleTheme}
          title={`Theme: ${themePreference.value} (click to cycle)`}
          aria-label={`Cycle theme (current: ${themePreference.value})`}
        >
          <SunMoon aria-hidden="true" size={15} />
        </Button>
      </nav>

      {errorMessage.value && (
        <div
          class={`${styles.banner} ${styles.bannerError}`}
          style={{ margin: '8px 12px 0' }}
          role="alert"
        >
          <span>{errorMessage.value}</span>
          <Button
            variant="ghost"
            size="sm"
            onClick={() => {
              errorMessage.value = null;
            }}
          >
            Dismiss
          </Button>
        </div>
      )}

      {isReplay && swarm && (
        <div
          class={`${styles.banner} ${styles.bannerWarn}`}
          style={{ margin: '8px 12px 0' }}
        >
          <span>
            Viewing historical snapshot at event #{replaySeq.value} / #{latestEventSeq.value}.
            Controls are paused until you return to Live.
          </span>
          <Button
            variant="outline"
            size="sm"
            onClick={() => replayController.goLive()}
          >
            Go Live
          </Button>
        </div>
      )}

      <main
        class={`${styles.main} ${tab === 'board' || tab === 'graph' ? styles.mainFlush : ''}`}
      >
        {loading.value ? (
          <div style={{ padding: '16px' }}>
            <div class={styles.emptyState}>
              <BeeAvatar name="coordinator" role="coordinator" state="active" size={38} />
              <div class={styles.emptyTitle}>Loading swarm state…</div>
            </div>
          </div>
        ) : !swarm ? (
          <div style={{ padding: '16px' }}>
            <div class={styles.emptyState}>
              <BeeAvatar name="coordinator" role="coordinator" state="active" size={44} />
              <div class={styles.emptyTitle}>No active swarms yet</div>
              <div>
                Start a swarm with <code>/swarm</code> or call <code>swarm_init</code> via MCP to
                monitor agents, tasks, board messages, and topology replay here.
              </div>
            </div>
          </div>
        ) : tab === 'overview' ? (
          <OverviewTab
            swarm={swarm}
            stats={stats}
            tasks={taskList}
            dependencies={rs.task_dependencies}
            members={memberList}
            viewMode={taskViewMode.value}
            statusFilter={taskStatusFilter.value}
            onChangeStatusFilter={(status) => {
              taskStatusFilter.value = status;
            }}
            selectedTaskId={selectedTaskId.value}
            isReplayMode={isReplay}
            busy={controlBusy.value}
            v2Bundle={bundle}
            v2Loading={v2Loading.value}
            v2Error={v2Error.value}
            approvingGateId={approvingGateId.value}
            approveGateError={approveGateError.value}
            artifactUrlBuilder={getArtifactFileUrl}
            onApproveStageGate={approveStageGate}
            onRefreshV2Bundle={() => void refreshV2Bundle(swarm.swarm_id)}
            onChangeViewMode={(m) => {
              taskViewMode.value = m;
            }}
            onSelectTask={(id) => {
              selectedTaskId.value = id;
            }}
            onOpenBoardForTask={(id) => jumpToBoard({ taskId: id })}
            onFocusMemberOnGraph={focusMemberOnGraph}
            onControlAction={sendControlAction}
          />
        ) : tab === 'board' ? (
          <BoardTab
            swarmStatus={swarm.status}
            posts={rs.posts}
            members={memberList}
            tasks={taskList}
            filter={boardFilter.value}
            lastReadPostSeq={lastRead}
            follow={boardFollow.value}
            isReplayMode={isReplay}
            highlightedPostSeq={highlightedPostSeq.value}
            busy={controlBusy.value}
            onFilterChange={updateBoardFilter}
            onClearFilters={clearBoardFilter}
            onFollowChange={(v) => {
              boardFollow.value = v;
            }}
            onMarkReadUpTo={markBoardReadUpTo}
            onFocusMemberOnGraph={focusMemberOnGraph}
            onSendUserPost={async ({ body, kind, task_id }) => {
              await sendControlAction({
                type: 'user_post',
                body,
                kind,
                ...(task_id ? { task_id } : {}),
              });
            }}
          />
        ) : tab === 'members' ? (
          <MembersTab
            members={memberList}
            tasks={taskList}
            filterGroup={memberFilterGroup.value}
            isReplayMode={isReplay}
            busy={controlBusy.value}
            memberTelemetry={bundle?.telemetry.by_member}
            onFilterGroupChange={(g) => {
              memberFilterGroup.value = g;
            }}
            onOpenBoardForMember={(name) => jumpToBoard({ from: name })}
            onOpenTask={jumpToTaskOverview}
            onFocusOnGraph={focusMemberOnGraph}
            onOpenThreadLink={openExternalLink}
            onControlAction={sendControlAction}
          />
        ) : tab === 'graph' ? (
          <GraphTab
            replayState={rs}
            events={events.value}
            latestEventSeq={latestEventSeq.value}
            mode={mode.value}
            replaySeq={replaySeq.value}
            isPlaying={isPlaying.value}
            playbackSpeed={playbackSpeed.value}
            selectedNodeName={selectedNodeName.value}
            selectedEdgeId={selectedEdgeId.value}
            onSelectNode={(n) => {
              selectedNodeName.value = n;
            }}
            onSelectEdge={(e) => {
              selectedEdgeId.value = e;
            }}
            onTogglePlay={() => replayController.togglePlay()}
            onStepBack={() => replayController.stepBack()}
            onStepForward={() => replayController.stepForward()}
            onScrub={(seq) => replayController.scrubTo(seq)}
            onSpeedChange={(sp) => replayController.setSpeed(sp)}
            onGoLive={() => replayController.goLive()}
            onOpenBoard={jumpToBoard}
            onOpenTask={jumpToTaskOverview}
            onOpenThreadLink={openExternalLink}
          />
        ) : (
          <>
          {isReplay && (
            <div class={styles.banner} role="status">
              Factory shows current data, not the selected replay event. Return to Live to monitor gate changes.
            </div>
          )}
          <FactoryTab
            swarm={swarm}
            bundle={bundle}
            tasks={isReplay ? undefined : taskList}
            onOpenTask={isReplay ? undefined : jumpToTaskOverview}
            onOpenStageGates={isReplay ? undefined : () => {
              focusStageGates.current = true;
              activeTab.value = 'overview';
            }}
            loading={v2Loading.value}
            error={v2Error.value}
            onRefresh={() => void refreshV2Bundle(swarm.swarm_id)}
            onSearchMemory={searchMemory}
            onSearchSkills={searchSkills}
            onSearchSkillsPage={searchSkillsPage}
            onListQuotas={listQuotas}
            onGetSystemResources={getSystemResources}
            onGetLeaderboard={getLeaderboard}
          />
          </>
        )}
      </main>
    </div>
  );
}
