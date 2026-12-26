import { randomUUID } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { readFile } from 'node:fs/promises';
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

  // ── 手表语音：会话列表 → DSH 语音服务转写 → 确认后提交给 AI ────────────
  const voiceStop = new AbortController();
  const voiceSignal = () => AbortSignal.any([shutdown.signal, voiceStop.signal]);
  let voiceBusy = false;

  const voiceError = error => {
    const message = typeof error === 'string' ? error : String(error?.message ?? '');
    if (['voice_unsupported', 'voice_not_ready', 'voice_empty', 'voice_no_session'].includes(message)) return message;
    return 'voice_failed';
  };

  const voiceAgents = () => (ctx.get('agents')?.list() ?? []).filter(agent => rootSession(agent.session));

  const voiceSessionList = () => {
    const titles = ctx.get('sessionTitle');
    const active = new Set(running.keys());
    return voiceAgents().slice(0, 20).map(agent => {
      const session = agent.session;
      let title = '';
      try { title = titles?.get(session)?.title ?? ''; } catch { /* 标题服务缺失时只用 id */ }
      if (!title) title = typeof session.header?.title === 'string' ? session.header.title : '';
      return { id: session.id, title: String(title || session.id).slice(0, 40), active: active.has(session.id) };
    });
  };

  const pickVoiceAgent = wanted => {
    const agents = voiceAgents();
    if (wanted) return agents.find(agent => agent.session.id === wanted) ?? null;
    for (const session of Array.from(running.keys()).reverse()) {
      const found = agents.find(agent => agent.session.id === session);
      if (found) return found;
    }
    return agents[0] ?? null;
  };

  const voiceTick = async () => {
    if (voiceBusy || shutdown.signal.aborted) return;
    voiceBusy = true;
    try {
      const signal = voiceSignal();
      const polled = await query({ method: 'poll_voice' }, signal);
      const job = polled?.voice;
      if (job && typeof job.id === 'string' && typeof job.path === 'string') {
        try {
          const speech = ctx.get('speechToText');
          if (!speech) throw new Error('voice_unsupported');
          const wav = await readFile(job.path);
          const spec = speech.resolve({ audio: new Uint8Array(wav), language: job.language || 'zh' });
          const result = await speech.transcribe(spec, signal);
          const text = typeof result?.text === 'string' ? result.text.trim() : '';
          if (!text) throw new Error('voice_empty');
          await query({ method: 'voice_result', id: job.id, text }, signal);
        } catch (error) {
          await query({ method: 'voice_result', id: job.id, error: voiceError(error) }, signal);
        }
      }
      const committed = await query({ method: 'poll_voice_commit' }, signal);
      const commit = committed?.commit;
      if (commit && typeof commit.id === 'string') {
        try {
          if (!ctx.get('agents')) throw new Error('voice_no_session');
          const agent = pickVoiceAgent(typeof commit.target === 'string' ? commit.target : '');
          if (!agent) throw new Error('voice_no_session');
          agent.followup({ content: [{ type: 'text', text: String(commit.text ?? '') }], source: { kind: 'user' } });
          await query({ method: 'voice_ack', id: commit.id, sent: true }, signal);
        } catch (error) {
          await query({ method: 'voice_ack', id: commit.id, sent: false, error: voiceError(error) }, signal);
        }
      }
    } catch { /* 岛仔没开或连接失败就跳过这一轮 */ }
    finally { voiceBusy = false; }
  };

  ctx.effect(() => {
    let tick = 0;
    const timer = setInterval(async () => {
      await voiceTick();
      tick += 1;
      if (tick % 4 === 0) {
        try {
          await query({ method: 'voice_sessions', sessions: voiceSessionList() }, voiceSignal());
        } catch { /* 忽略 */ }
      }
    }, 400);
    timer.unref();
    return () => { clearInterval(timer); voiceStop.abort(); };
  }, '岛仔：手表语音');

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
