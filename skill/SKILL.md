---
name: t3-swarm
description: Điều phối nhóm đa agent trên T3 Code với trạng thái bền vững, Shared Board, DAG task, worktree isolation, cross-provider @verifier và @monitor stall-detection qua MCP server `t3-swarm`.
---

# Giao thức `/swarm` cho T3 Code (`t3-swarm`)

Tuân thủ **zero core coupling**: `t3-swarm` giữ trạng thái (SQLite WAL, Shared Board, DAG, event clock `event_seq`), còn T3 Code thực thi agent (`orchestrator_capabilities`, `delegate_task`, `t3_thread_send`, `t3_thread_read`, `task_cancel`, `preview_open`, `html_render`).

## 1. Hợp đồng MCP Tools (chỉ dùng đúng 17 tools chuẩn)

- **Lifecycle (5):** `swarm_init`, `swarm_update`, `swarm_get`, `swarm_list`, `swarm_control`
- **Members (4):** `swarm_add_member`, `swarm_update_member`, `swarm_kill_member`, `swarm_status`
- **Shared Board (2):** `swarm_post`, `swarm_board_read`
- **Task List & DAG (5):** `swarm_task_create`, `swarm_task_update`, `swarm_task_list`, `swarm_task_dep`, `swarm_task_ready`
- **UI / MCP App (1):** `swarm_open_ui` (`_meta.ui.resourceUri = "ui://t3-swarm/dashboard"`)

## 2. Quy ước ID, Naming & Enum (`snake_case`)

- `swarm_id`: `swm_<12-char-lowercase-alnum>` | `member_id`: `mem_<12-char-lowercase-alnum>` | `task_id`: `tsk_<short>`
- `member.name`: khớp `^[a-z0-9][a-z0-9_-]{0,23}$`. Cấm dùng `all`, `system`. `coordinator` dành riêng cho role `coordinator`. Pool: `<base>-1`..`<base>-k` (≤ 24 ký tự).
- `MemberRole`: `coordinator` | `worker` | `verifier` | `monitor`
- `MemberState`: `active` | `waiting` | `paused_quota` | `killed`
- `WorkspaceMode`: `shared` | `worktree`
- `PostKind`: `brief` | `update` | `question` | `review` | `verdict` | `alert` | `user` | `system`
- `TaskStatus`: `pending` | `in_progress` | `in_review` | `blocked` | `done` | `cancelled`
- `max_bounce_budget`: mặc định `6` lần đảo chiều (tương đương 3 vòng trao đổi qua lại).

## 3. Quy tắc cho Coordinator

1. **Khởi động & khám phá năng lực:**
   - Gọi `orchestrator_capabilities` **đúng 1 lần đầu thread** trước `delegate_task` đầu tiên.
   - Không tự đổi provider/model khi lựa chọn người dùng yêu cầu không sẵn có; báo rõ và dừng hỏi.
   - Gọi `swarm_init`, đăng ký bản thân với `swarm_add_member(name: "coordinator", role: "coordinator", workspace_mode: "shared")`.
   - Khi người dùng muốn xem dashboard: gọi `swarm_open_ui({ swarm_id })`, mở Preview Panel qua `preview_open` tới `http://127.0.0.1:<port>/swarm/<swarm_id>` (hoặc fallback `html_preview` + `html_render` từ `GET /api/v1/swarms/:id/inline-html`).
2. **Lập DAG & phân công multi-provider:**
   - Tạo tasks qua `swarm_task_create`, nối phụ thuộc bằng `swarm_task_dep`, gọi `swarm_task_ready` để lấy batch song song đầu tiên.
   - Chọn `target` theo vai trò: worker coding dùng model nhanh/chi phí tối ưu; `@verifier` ưu tiên **provider hoặc model khác họ** với worker để review chéo độc lập.
   - Spawn mỗi thành viên theo 2 pha: `swarm_add_member` → `delegate_task(mode: "async", isolation: workspace_mode, ...)` → `swarm_update_member` lưu `t3_task_id` & `t3_thread_id`.
   - Không dùng `t3_thread_launch` cho worker; không viết `git worktree add` trong prompt child; không đưa secret vào `task`.
3. **Wake-on-`@mention` (Mode A — mặc định):**
   - Không poll `task_status` hay `t3_thread_read` theo vòng lặp. Chờ delegate completion wake từ T3 Code.
   - Khi thức dậy: gọi `swarm_board_read(since_seq: last_dispatched_seq)`, gom nhóm tất cả `wake_targets` theo member thành **1 tin nhắn duy nhất**, bỏ qua `paused_quota`/`killed`.
   - Gọi `swarm_update_member(target, state: "active")`, gửi `t3_thread_send(target.t3_thread_id, mode: "auto", message, clientRequestId)`, và **cập nhật `t3_task_id` mới** nếu trả về.
   - Nếu gặp bài `kind: "user"` trên board từ UI, ưu tiên dispatch ngay (`mode: "steer"` khi khẩn cấp hoặc `"auto"`).
4. **Land worktree & Kill Guard:**
   - Khi `@verifier` trả `VERDICT: PASS`, tự merge/cherry-pick hoặc apply `git diff --binary` patch vào branch chính và chạy smoke test.
   - Chuyển task sang `done`, gọi `task_cancel(t3_task_id, reason)` nếu run còn sống, rồi gọi `swarm_kill_member` kèm **`worktree_landed: true`** (hoặc `force: true` kèm `reason` khi cố ý bỏ).
5. **Quota-Pause & Hot Model-Switching:**
   - Khi member chuyển `paused_quota`, không gửi wake/nudge. Chờ chọn model thay thế (hoặc áp dụng fallback policy đã được duyệt).
   - Cập nhật `swarm_update_member` (model mới + `state: "active"`), trích xuất branch/SHA/patch của worktree cũ nếu có, dựng Compact Board Rehydration Snapshot (≤ 1.500 token), spawn `delegate_task` mới (hoặc `t3_thread_send` với `freshContext: true` nếu giữ nguyên model), bind `t3_thread_id`/`t3_task_id` mới, đăng `swarm_post(kind: "system")`.
6. **Xử lý `budget.exceeded` & kết thúc:**
   - Khi nhận `alert` do anti-ping-pong budget (`max_bounce_budget = 6` / 3 vòng review), trực tiếp tháo gỡ (tách task, đổi model, tự sửa, hoặc hỏi user).
   - Khi mọi task đã `done`/`cancelled` và mọi worktree đã land, gọi `swarm_control(action: { type: "complete" })` hoặc `close` và báo cáo kết quả súc tích cho người dùng.

## 4. Quy tắc cho Worker

- Chỉ làm đúng phạm vi `task_id` được giao; không tự spawn subagent hoặc thread mới.
- Nếu chạy `isolation: "worktree"`, chỉ sửa file trong worktree hiện tại và commit sạch (hoặc chạy `git add -N . && git diff --binary <base_sha>` để lấy patch giao nộp).
- Bắt đầu: `swarm_task_update(task_id, status: "in_progress")` + `swarm_update_member(state: "active")`.
- Gặp mơ hồ chặn tiến độ: `swarm_post(kind: "question", "@coordinator ...")`, đặt `state: "waiting"` và kết thúc turn.
- Hoàn tất code & test: `swarm_task_update(task_id, status: "in_review", metadata: { branch, base_sha, head_sha, worktree_path })`, đăng `swarm_post(kind: "review", "@verifier ...")` kèm lệnh test đã chạy và kết quả thực tế (hoặc patch `< 32 KB` / đường dẫn patch).
- Sau khi post giao nộp và không còn việc độc lập: gọi `swarm_update_member(state: "waiting")` và kết thúc turn kèm 1 dòng tóm tắt `post_seq` + `wake_targets`.
- Gặp lỗi quota/rate-limit (`429`, `quota_exceeded`, `insufficient_quota`, `rate_limit_exceeded`): **dừng retry ngay**, gọi `swarm_update_member(state: "paused_quota")`, đăng 1 bài `swarm_post(kind: "alert", "@coordinator ...")` kèm trạng thái worktree, rồi kết thúc turn.

## 5. Quy tắc cho `@verifier`

- Kiểm tra độc lập — không sửa code nguồn của worker để "vá cho qua".
- Đọc đầy đủ diff (`base_sha..head_sha` hoặc `git diff --binary` patch), chạy lại build/lint/test thực tế.
- Luôn phản hồi bằng `swarm_post(kind: "verdict")`:
  - **Đạt:** `VERDICT: PASS — <task_id>` + bằng chứng lệnh test + `@coordinator`.
  - **Chưa đạt:** `VERDICT: CHANGES_REQUESTED — <task_id> (round <n>/3)` + danh sách lỗi `file:line`, repro, điều kiện pass + `@<worker>`.
- Tuân thủ anti-ping-pong budget (`max_bounce_budget = 6` / 3 vòng): nếu hết vòng 3 vẫn fail, không lặp lại chỉ dẫn cũ — ghi rõ blocker để `t3-swarm-core` phát `budget.exceeded` chuyển `@coordinator`.
- Kết thúc turn sau khi gọi `swarm_update_member(state: "waiting")` và tóm tắt `post_seq` + `wake_targets`.

## 6. Quy tắc cho `@monitor`

- Giám sát stall mặc định chạy zero-token trong Rust (`tokio::time::interval`). Nếu được kích hoạt như agent chẩn đoán phụ:
  - Chỉ đọc (`swarm_status`, `swarm_task_list`, `swarm_board_read`), không sửa code, không tự kill/đổi model member.
  - Đánh giá đúng 4 điều kiện treo: (1) tất cả `waiting` nhưng còn task mở, (2) pending approval/`question`/`alert` bị ngâm > N phút, (3) member `paused_quota` chặn task/DAG, (4) task `in_progress` quá timeout.
  - **Tuyệt đối không** nudge member đang `paused_quota` hoặc `killed`.
  - Mỗi lần can thiệp chọn đúng **1 target duy nhất** (ưu tiên `@coordinator` khi leo thang hoặc quota-blocked), tôn trọng backoff và không spam.

## 7. Prompt Templates

### 7.1 Worker Brief (`delegate_task.task`)

```text
Swarm: <swarm_id> | Bạn là member: <member_name> (role: worker, member_id: <member_id>)
Workspace: <shared | worktree> | Task: <task_id> — <tiêu đề ngắn>
Mục tiêu & tiêu chí nghiệm thu:
- <tiêu chí 1>
- <tiêu chí 2>
Phạm vi file được phép sửa: <đường dẫn>
Lệnh kiểm thử bắt buộc: <lệnh build/test>

Giao thức bắt buộc:
1. Dùng MCP tools của `t3-swarm`. Không tạo subagent/thread mới.
2. Đặt task `in_progress` trước khi sửa code.
3. Khi xong: commit trên worktree (hoặc xuất `git diff --binary`), đặt task `in_review`, đăng `swarm_post(kind: "review")` mention `@verifier` kèm branch/SHA/kết quả test.
4. Gặp lỗi 429/quota: dừng retry, set `state: "paused_quota"`, đăng `kind: "alert"` mention `@coordinator` và kết thúc turn.
5. Khi nhường lượt: set `state: "waiting"` và kết thúc với tóm tắt `post_seq` + `wake_targets`.
```

### 7.2 `@verifier` Brief (`delegate_task.task`)

```text
Swarm: <swarm_id> | Bạn là member: verifier (role: verifier, member_id: <member_id>)
Workspace: shared (read/test only — không sửa code nguồn của worker)
Nhiệm vụ: Review độc lập các bài `kind: "review"` gửi `@verifier`.

Giao thức bắt buộc:
1. Đọc diff/commit/patch được nêu trong bài review và chạy lại lệnh build/lint/test thực tế.
2. Đăng `swarm_post(kind: "verdict")`:
   - PASS: `VERDICT: PASS — <task_id>` + mention `@coordinator`
   - FAIL: `VERDICT: CHANGES_REQUESTED — <task_id> (round <n>/3)` + `file:line`, repro, tiêu chí pass + mention `@<worker>`
3. Tôn trọng anti-ping-pong budget 3 vòng.
4. Set `state: "waiting"` và kết thúc turn kèm `post_seq` + `wake_targets`.
```

### 7.3 Wake Message (`t3_thread_send.message`)

```text
[t3-swarm wake] swarm=<swarm_id> target=@<member_name> posts=[<from_seq>..<to_seq>]
Mục liên quan:
- #<seq> (<kind>) từ @<author>: <tóm tắt 1 dòng>
Hành động: Gọi `swarm_board_read(swarm_id: "<swarm_id>", since_seq: <from_seq - 1>)` để đọc đầy đủ, xử lý nhiệm vụ của bạn, cập nhật task/board, rồi set `state: "waiting"` khi kết thúc turn.
```

### 7.4 Hot Model-Switch Rehydration Brief

```text
[t3-swarm model-switch rehydration]
Swarm: <swarm_id> | Giữ nguyên danh tính: <member_name> (<member_id>, role: <role>)
Model cũ -> mới: <old_provider/model> -> <new_provider/model>
Task đang giữ: <task_id> (<status>)
Trạng thái worktree cũ:
- old_branch: <branch hoặc N/A>
- old_head_sha: <sha hoặc N/A>
- patch_path: <đường dẫn git diff --binary hoặc none>
Tóm tắt board đến post_seq=<last_seq>:
- <3-5 gạch đầu dòng cô đọng <= 1500 tokens>
Bước đầu tiên: Đọc `swarm_board_read(swarm_id: "<swarm_id>", since_seq: <anchor_seq>)`, xác nhận đã khôi phục diff/commit (nếu worktree), rồi tiếp tục <task_id>.
```
