import { randomUUID } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { setTimeout as delay } from 'node:timers/promises';
import { send, startNavigation } from './transport.mjs';

export const name = 'daozai-deepseek-harness';
export const inject = ['agents', 'userQuestions'];

export function apply(ctx) {
  const config = JSON.parse(readFileSync(new URL('./connection.json', import.meta.url), 'utf8'));
  const query = (request, signal) => send(config.file, request, signal);
  ctx.effect(() => startNavigation(config, query), '岛仔：会话跳转');
  attach(ctx, query);
}

const rootSession = session => !!session?.id && session.header?.origin !== 'subagent';
const truncate = (text, limit) => {
  const value = typeof text === 'string' ? text : '';
  if (!value || limit <= 0) return '';
  const bytes = Buffer.from(value);
  if (bytes.length <= limit) return value;
  let end = limit;
  while (end > 0 && (bytes[end] & 0xc0) === 0x80) end--;
  return bytes.subarray(0, end).toString('utf8');
};

const questionOffer = questions => {
  if (!Array.isArray(questions) || !questions.length || questions.some(q => q?.intent)) return null;
  return { kind: 'question', questions: questions.map(q => ({ id: q.id, prompt: q.question,
    detail: q.detail ?? '', multiple: q.multiSelect === true,
    options: (q.options ?? []).map(o => ({ label: o.label, description: o.description ?? '' })) })) };
};

export function attach(ctx, query) {
  const shutdown = new AbortController();
  const running = new Map();
  const turns = new WeakMap();
  const handled = new Set();
  let waiting = false;
  let refreshing = false;

  // ── DSH 原生桥接（契约 v1）：dsh_sessions / dsh_state / dsh_event / poll_dsh_command ──
  const dshStop = new AbortController();
  const dshSignal = () => AbortSignal.any([shutdown.signal, dshStop.signal]);
  const dshService = name => { try { return ctx.get(name); } catch { return undefined; } };
  const dshController = () => dshService('sessionController');
  let dshBusy = false;
  let dshSelected = '';
  let dshLastState = '';
  const dshEventQueue = [];

  const dshBlockText = content => Array.isArray(content)
    ? content.filter(block => block?.type === 'text' && typeof block.text === 'string').map(block => block.text).join('\n')
    : '';

  const dshReasoningText = stream => {
    if (!Array.isArray(stream)) return '';
    let text = '';
    for (const record of stream) {
      if (record?.type === 'reasoning-chunks' && Array.isArray(record.texts)) text += record.texts.join('');
      else if (record?.type === 'chunk' && record.chunk?.type === 'reasoning-delta' && typeof record.chunk.text === 'string') text += record.chunk.text;
      if (text.length > 16000) break;
    }
    return text;
  };

  const dshEventDto = (sessionId, event) => {
    const seq = Number(event?.seq);
    if (!Number.isFinite(seq)) return null;
    const data = event?.data ?? {};
    let kind = '';
    let text = '';
    let name = '';
    let callId = '';
    let args = '';
    let isError = false;
    switch (event?.type) {
      case 'turn/start':
        kind = 'turn_start';
        break;
      case 'turn/end':
        kind = 'turn_end';
        text = String(data.reason?.kind ?? '');
        break;
      case 'assistant/message':
        kind = 'text';
        text = dshBlockText(data.message?.content);
        break;
      case 'assistant/attempt': {
        kind = 'reasoning';
        text = dshReasoningText(data.stream);
        if (!text) return null;
        break;
      }
      case 'tool/call':
        kind = 'tool_call';
        name = typeof data.name === 'string' ? data.name : '';
        callId = typeof data.callId === 'string' ? data.callId : '';
        args = typeof data.arguments === 'string' ? data.arguments : '';
        break;
      case 'tool/result':
        kind = 'tool_result';
        callId = typeof data.message?.toolCallId === 'string' ? data.message.toolCallId : '';
        isError = data.message?.isError === true;
        text = dshBlockText(data.message?.content);
        break;
      default:
        return null;
    }
    return {
      session_id: String(sessionId ?? ''),
      seq,
      kind,
      text: truncate(text, 4000),
      name: truncate(name, 4000),
      call_id: truncate(callId, 4000),
      args: truncate(args, 500),
      is_error: isError,
    };
  };

  const dshQueueEvent = (sessionId, event) => {
    try {
      const dto = dshEventDto(sessionId, event);
      if (!dto) return;
      if (dshEventQueue.length >= 1000) dshEventQueue.shift();
      dshEventQueue.push(dto);
    } catch { /* 事件投影失败不影响原监听 */ }
  };

  const dshFlushEvents = async signal => {
    for (let count = 0; count < 24 && dshEventQueue.length; count++) {
      const dto = dshEventQueue.shift();
      try {
        const reply = await query({ method: 'dsh_event', ...dto }, signal);
        if (reply === null) break;
      } catch { break; }
    }
  };

  const dshSessionsSnapshot = async (controller, signal) => {
    const listed = await controller.list({}, signal);
    const items = Array.isArray(listed?.items) ? listed.items : [];
    const rows = [];
    for (const item of items) {
      const id = typeof item?.sessionId === 'string' ? item.sessionId : '';
      if (!id) continue;
      let sessionObject;
      try { sessionObject = dshService('agents')?.get?.(id)?.session; } catch { /* 可选 */ }
      let title = '';
      for (const target of [sessionObject, item]) {
        if (!target) continue;
        try {
          const candidate = dshService('sessionTitle')?.get?.(target)?.title;
          if (typeof candidate === 'string' && candidate) { title = candidate; break; }
        } catch { /* 可选 */ }
      }
      if (!title) {
        try {
          const candidate = item?.projections?.values?.title;
          if (typeof candidate === 'string' && candidate) title = candidate;
        } catch { /* 可选 */ }
      }
      if (!title && typeof item?.title === 'string') title = item.title;
      let preset = null;
      try {
        const candidate = controller.presetForSession?.(sessionObject ?? item);
        if (typeof candidate === 'string' && candidate) preset = candidate;
      } catch { /* 可选 */ }
      if (preset === null) {
        try {
          const candidate = dshService('agentPresets')?.presetForSession?.(sessionObject ?? item);
          if (typeof candidate === 'string' && candidate) preset = candidate;
        } catch { /* 可选 */ }
      }
      if (preset === null && typeof item?.agentPreset === 'string' && item.agentPreset) preset = item.agentPreset;
      if (preset === null && typeof sessionObject?.header?.agentPreset === 'string' && sessionObject.header.agentPreset) preset = sessionObject.header.agentPreset;
      rows.push({
        id,
        title,
        cwd: typeof item?.cwd === 'string' ? item.cwd : '',
        running: item?.running === true,
        updated_at: Number.isFinite(Number(item?.updatedAt)) ? Number(item.updatedAt) : 0,
        blank: item?.blank === true,
        agent_preset: preset,
      });
    }
    rows.sort((a, b) => b.updated_at - a.updated_at);
    return rows.slice(0, 20);
  };

  const dshPushSessions = async signal => {
    const controller = dshController();
    if (!controller?.list) throw new Error('DSH 会话服务不可用（需要 DSH 0.3+）');
    const sessions = await dshSessionsSnapshot(controller, signal);
    await query({ method: 'dsh_sessions', sessions }, signal);
  };

  const dshPushState = async signal => {
    if (!dshSelected) return;
    const controller = dshController();
    if (!controller?.state) return;
    const state = await controller.state({ sessionId: dshSelected }, signal);
    if (!state) return;
    const cursor = Number(state.cursor);
    const payload = {
      method: 'dsh_state',
      session_id: dshSelected,
      cursor: Number.isFinite(cursor) ? cursor : 0,
      active: state.active === true,
      running: state.running === true,
      queue: Array.isArray(state.queue) ? state.queue.length
        : (typeof state.queue === 'number' ? state.queue : 0),
      pending_input: Array.isArray(state.pendingInput) ? [...state.pendingInput] : [],
    };
    const key = JSON.stringify(payload);
    if (key === dshLastState) return;
    await query(payload, signal);
    dshLastState = key;
  };

  const dshSelectSession = id => {
    if (typeof id !== 'string' || !id) return;
    if (dshSelected !== id) { dshSelected = id; dshLastState = ''; }
  };

  const dshErrorText = error => {
    const message = typeof error === 'string' ? error : String(error?.message ?? '');
    if (/[\u4e00-\u9fff]/.test(message)) return message.slice(0, 120);
    const code = typeof error?.code === 'string' ? error.code : '';
    if (code.includes('not-found')) return '会话不存在';
    if (code.includes('agent-busy')) return '会话正忙';
    if (code.includes('bad-request')) return '请求参数无效';
    if (code.includes('cancelled')) return '操作已取消';
    return '操作失败';
  };

  const dshPlaceholderDto = (sessionId, seq) => ({
    session_id: sessionId, seq, kind: 'reasoning', text: '', name: '', call_id: '', args: '', is_error: false,
  });

  const dshRead = async (command, signal) => {
    const sessionId = typeof command?.session_id === 'string' ? command.session_id : '';
    if (!sessionId) throw new Error('缺少 session_id');
    const controller = dshController();
    if (!controller?.events) throw new Error('DSH 会话服务不可用（需要 DSH 0.3+）');
    dshSelectSession(sessionId);
    const afterRaw = Number(command?.after_seq);
    const afterSeq = Number.isSafeInteger(afterRaw) && afterRaw > 0 ? afterRaw : 0;
    const maxRaw = Number(command?.max);
    const max = Number.isSafeInteger(maxRaw) && maxRaw > 0 ? maxRaw : 200;
    const address = { kind: 'session', sessionId };
    let page = await controller.events({ address, maxMessages: max }, signal);
    const records = [];
    let previousFirst = Infinity;
    for (let count = 0; count < 40 && page; count++) {
      const chunk = Array.isArray(page.records) ? page.records : [];
      records.push(...chunk);
      const seqs = chunk.map(record => Number((record?.event ?? record)?.seq)).filter(Number.isFinite);
      const first = seqs.length ? Math.min(...seqs) : 0;
      if (!page.hasMore || first <= afterSeq + 1 || first >= previousFirst) break;
      previousFirst = first;
      page = await controller.events({ address, beforeSeq: first, maxMessages: max }, signal);
    }
    const bySeq = new Map();
    for (const record of records) {
      const wire = record?.event ?? record;
      const dto = dshEventDto(sessionId, wire);
      const seq = Number(wire?.seq);
      if (!Number.isFinite(seq) || seq <= afterSeq) continue;
      if (dto) bySeq.set(seq, dto);
      else if (!bySeq.has(seq)) bySeq.set(seq, dshPlaceholderDto(sessionId, seq));
    }
    const direct = [...bySeq.values()].sort((a, b) => a.seq - b.seq);
    const events = [];
    let expect = afterSeq + 1;
    for (const dto of direct) {
      while (expect < dto.seq && events.length < 5000) events.push(dshPlaceholderDto(sessionId, expect++));
      events.push(dto);
      expect = dto.seq + 1;
    }
    const packed = [];
    let bytes = 0;
    let cut = false;
    for (const dto of events) {
      const size = Buffer.byteLength(JSON.stringify(dto)) + 1;
      if (bytes + size > 110 * 1024) { cut = true; break; }
      packed.push(dto);
      bytes += size;
    }
    const cursor = packed.length ? packed[packed.length - 1].seq : afterSeq;
    return { events: packed, has_more: cut || packed.length < events.length, cursor };
  };

  const dshRunCommand = async (command, signal) => {
    switch (command?.kind) {
      case 'list': {
        await dshPushSessions(signal);
        return {};
      }
      case 'read':
        return await dshRead(command, signal);
      case 'create': {
        const controller = dshController();
        if (!controller?.create) throw new Error('DSH 会话服务不可用（需要 DSH 0.3+）');
        const request = {};
        if (typeof command.cwd === 'string' && command.cwd) request.cwd = command.cwd;
        request.agentPreset = typeof command.agent_preset === 'string' && command.agent_preset ? command.agent_preset : 'daozai-slim';
        const created = await controller.create(request);
        const sessionId = typeof created?.sessionId === 'string' ? created.sessionId : '';
        if (!sessionId) throw new Error('创建会话失败');
        const agentPreset = typeof created?.agentPreset === 'string' && created.agentPreset ? created.agentPreset : request.agentPreset;
        dshSelectSession(sessionId);
        try { await dshPushSessions(signal); } catch { /* 列表刷新失败不影响创建结果 */ }
        return { session_id: sessionId, agent_preset: agentPreset };
      }
      case 'prompt': {
        const sessionId = typeof command.session_id === 'string' ? command.session_id : '';
        if (!sessionId) throw new Error('缺少 session_id');
        const text = typeof command.text === 'string' ? command.text : '';
        if (!text) throw new Error('缺少消息内容');
        const requestId = typeof command.request_id === 'string' ? command.request_id : '';
        if (!requestId) throw new Error('缺少 request_id');
        const controller = dshController();
        if (!controller?.prompt) throw new Error('DSH 会话服务不可用（需要 DSH 0.3+）');
        await controller.prompt({ requestId, sessionId, mode: 'queue',
          content: [{ type: 'text', text }], clientTimeZone: 'Asia/Shanghai' }, signal);
        dshSelectSession(sessionId);
        return { accepted: true };
      }
      case 'cancel': {
        const sessionId = typeof command.session_id === 'string' ? command.session_id : '';
        if (!sessionId) throw new Error('缺少 session_id');
        const controller = dshController();
        if (!controller?.cancel) throw new Error('DSH 会话服务不可用（需要 DSH 0.3+）');
        await controller.cancel({ sessionId });
        dshSelectSession(sessionId);
        return { accepted: true };
      }
      default:
        throw new Error('未知命令');
    }
  };

  const dshTick = async () => {
    if (dshBusy || shutdown.signal.aborted || !dshController()) return;
    dshBusy = true;
    const signal = dshSignal();
    try {
      try { await dshFlushEvents(signal); } catch { /* 忽略 */ }
      try {
        const polled = await query({ method: 'poll_dsh_command' }, signal);
        const command = polled?.command;
        if (command && typeof command === 'object') {
          const id = typeof command.id === 'string' ? command.id : String(command.id ?? '');
          let ok = true;
          let result = {};
          let error = '';
          try { result = (await dshRunCommand(command, signal)) ?? {}; }
          catch (failure) { ok = false; error = dshErrorText(failure); }
          try {
            if (ok) await query({ method: 'dsh_command_result', id, ok: true, result }, signal);
            else await query({ method: 'dsh_command_result', id, ok: false, error }, signal);
          } catch { /* 忽略 */ }
        }
      } catch { /* 忽略 */ }
      try { await dshPushState(signal); } catch { /* 忽略 */ }
    } finally { dshBusy = false; }
  };

  // ── 手表键盘文字：会话列表 → 轮询 poll_input_commit → agent.followup → ack ──
  const inputStop = new AbortController();
  const inputSignal = () => AbortSignal.any([shutdown.signal, inputStop.signal]);
  let inputBusy = false;

  const inputAgents = () => (ctx.get('agents')?.list() ?? []).filter(agent => rootSession(agent.session));

  const inputSessionList = () => {
    const titles = ctx.get('sessionTitle');
    const active = new Set(running.keys());
    return inputAgents().slice(0, 20).map(agent => {
      const session = agent.session;
      let title = '';
      try { title = titles?.get(session)?.title ?? ''; } catch { /* 标题服务缺失时只用 id */ }
      if (!title) title = typeof session.header?.title === 'string' ? session.header.title : '';
      return { id: session.id, title: String(title || session.id).slice(0, 40), active: active.has(session.id) };
    });
  };

  const pickInputAgent = wanted => {
    const agents = inputAgents();
    if (wanted) return agents.find(agent => agent.session.id === wanted) ?? null;
    for (const session of Array.from(running.keys()).reverse()) {
      const found = agents.find(agent => agent.session.id === session);
      if (found) return found;
    }
    return agents[0] ?? null;
  };

  const inputTick = async () => {
    if (inputBusy || shutdown.signal.aborted) return;
    inputBusy = true;
    try {
      const signal = inputSignal();
      const polled = await query({ method: 'poll_input_commit' }, signal);
      const commit = polled?.commit;
      if (commit && typeof commit.id === 'string') {
        try {
          if (!ctx.get('agents')) throw new Error('input_no_session');
          const agent = pickInputAgent(typeof commit.target === 'string' ? commit.target : '');
          if (!agent) throw new Error('input_no_session');
          agent.followup({ content: [{ type: 'text', text: String(commit.text ?? '') }], source: { kind: 'user' } });
          await query({ method: 'input_ack', id: commit.id, sent: true }, signal);
        } catch (error) {
          const message = typeof error === 'string' ? error : String(error?.message ?? '');
          const code = message === 'input_no_session' ? message : 'input_send_failed';
          await query({ method: 'input_ack', id: commit.id, sent: false, error: code }, signal);
        }
      }
    } catch { /* 岛仔没开或连接失败就跳过这一轮 */ }
    finally { inputBusy = false; }
  };

  ctx.effect(() => {
    let tick = 0;
    const timer = setInterval(async () => {
      await inputTick();
      await dshTick();
      tick += 1;
      if (tick % 4 === 0) {
        try {
          await query({ method: 'input_sessions', sessions: inputSessionList() }, inputSignal());
        } catch { /* 忽略 */ }
        try {
          await dshPushSessions(dshSignal());
        } catch { /* 忽略 */ }
      }
    }, 400);
    timer.unref();
    return () => { clearInterval(timer); inputStop.abort(); dshStop.abort(); };
  }, '岛仔：手表键盘文字');

  async function decision(session, interaction, aborted) {
    if (waiting || !rootSession(session) || !interaction || shutdown.signal.aborted || aborted?.aborted) return null;
    waiting = true;
    const signal = aborted ? AbortSignal.any([shutdown.signal, aborted]) : shutdown.signal;
    const id = randomUUID();
    const status = { method: 'status_update', id, session: session.id, action_label: '回到会话',
      title: interaction.kind === 'approval' ? '等待审批' : '等待回答', ttl_seconds: 8, interaction };
    let published = false;
    try {
      // 刚进入一轮时，任务状态可能占用同一刷新间隔。
      let result = await query(status, signal);
      if (result?.error === 'busy') {
        await delay(300, undefined, { signal });
        result = await query(status, signal);
      }
      if (!result?.ok || !result.preview) return null;
      published = true;
      let refreshAt = Date.now() + 2400;
      while (!signal.aborted) {
        const reply = await query({ method: 'poll_decision', id }, signal);
        if (!reply?.ok) return null;
        if (reply.decision) return reply.decision;
        if (Date.now() >= refreshAt) {
          const refreshed = await query(status, signal);
          if (!refreshed?.ok || !refreshed.preview) return null;
          refreshAt = Date.now() + 2400;
        }
        await delay(300, undefined, { signal });
      }
      return null;
    } catch {
      return null;
    } finally {
      if (published) await query({ method: 'status_clear', id });
      waiting = false;
    }
  }

  ctx.on('session/event', (session, event) => {
    if (!rootSession(session)) return;
    dshQueueEvent(session.id, event);
    const data = event?.data ?? {};
    const turn = turns.get(session);
    if (event.type === 'turn/start') {
      const next = { id: randomUUID(), text: '', calls: new Map() };
      turns.set(session, next);
      if (running.size >= 16) running.delete(running.keys().next().value);
      running.set(session.id, next.id);
    } else if (turn && event.type === 'assistant/message') {
      const content = data.message?.content;
      if (Array.isArray(content)) {
        const text = content.filter(block => block?.type === 'text').map(block => block.text).join('\n');
        if (text) turn.text = truncate(text, 32000);
      }
    } else if (turn && event.type === 'tool/call' && turn.calls.size < 64 && typeof data.arguments === 'string'
        && Buffer.byteLength(data.arguments) <= 12000) {
      turn.calls.set(data.callId, { name: data.name, operation: data.arguments });
    } else if (turn && event.type === 'tool/result') {
      turn.calls.delete(data.message?.toolCallId);
    } else if (turn && event.type === 'turn/end') {
      turns.delete(session);
      running.delete(session.id);
      void (async () => {
        await query({ method: 'status_clear', id: turn.id });
        const preview = (await query({ method: 'status' }))?.preview;
        await query({ method: 'complete', id: turn.id, session: session.id, markdown: preview ? turn.text : '' });
      })();
    }
  }, { global: true });

  ctx.on('approval/request', async (req, next) => {
    const session = req.agent?.session;
    const call = turns.get(session)?.calls.get(req.callId);
    const operation = call?.name === req.toolName ? call?.operation ?? '' : '';
    const cwd = typeof session?.header?.cwd === 'string' ? session.header.cwd : '';
    const reply = await decision(session, { kind: 'approval', tool: req.toolName,
      cwd, operation, reason: truncate(req.reason, 2300) }, req.signal);
    if (req.signal?.aborted) return 'cancelled';
    if (reply?.decision === 'allow_once' && cwd && operation) return 'allowed-once';
    if (reply?.decision === 'deny') return 'rejected';
    return next();
  }, { prepend: true });

  ctx.on('user-questions/request', async (req, next) => {
    const reply = await decision(req.agent?.session, questionOffer(req.questions), req.signal);
    if (req.signal?.aborted) throw req.signal.reason;
    if (reply?.decision === 'answer' && Array.isArray(reply.answers)) return { answers: reply.answers };
    return next();
  }, { prepend: true });

  ctx.effect(() => {
    const timer = setInterval(async () => {
      if (waiting || refreshing) return;
      refreshing = true;
      try {
        const service = ctx.get('userQuestions');
        const continued = (ctx.get('agents')?.list() ?? []).filter(agent => rootSession(agent.session))
          .flatMap(agent => (service?.continued?.(agent) ?? []).map(question => ({ agent, question,
            key: JSON.stringify([agent.session.id, question.callId]) })));
        const active = new Set(continued.map(item => item.key));
        for (const key of handled) if (!active.has(key)) handled.delete(key);
        const queued = continued.find(item => !handled.has(item.key) && questionOffer(item.question.questions));
        if (queued) {
          const { agent, question, key } = queued;
          const snapshot = questionOffer(question.questions);
          const lifetime = new AbortController();
          const current = () => service.continued?.(agent)?.find(item => item.callId === question.callId);
          const original = JSON.stringify(snapshot);
          const watcher = setInterval(() => {
            if (JSON.stringify(questionOffer(current()?.questions)) !== original) lifetime.abort();
          }, 450);
          try {
            const reply = await decision(agent.session, snapshot, lifetime.signal);
            if (reply?.decision === 'return_to_client') handled.add(key);
            if (reply?.decision === 'answer' && !lifetime.signal.aborted && Array.isArray(reply.answers)
                && JSON.stringify(questionOffer(current()?.questions)) === original) {
              handled.add(key);
              await service.answer(agent, question.callId, { answers: reply.answers });
            }
          } finally {
            clearInterval(watcher);
          }
          return;
        }
        const entry = Array.from(running.entries()).at(-1);
        if (entry) {
          const [session, id] = entry;
          await query({ method: 'status_update', id, session, title: '处理中',
            action_label: '回到会话', ttl_seconds: 8 }, shutdown.signal);
        }
      } catch { /* 原生客户端可能已先处理同一个问题。 */ }
      finally { refreshing = false; }
    }, 1500);
    timer.unref();
    return () => { clearInterval(timer); shutdown.abort(); };
  }, '岛仔：任务状态和延后提问');
}
