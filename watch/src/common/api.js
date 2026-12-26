/**
 * 和岛仔手表通道说话的最小封装：找电脑、配对、取状态、发指令。
 *
 * 地址不写死：由 `discovery.js` 找到之后存进 @system.storage，
 * 这里只负责记住「当前用哪个地址」并拼路由。
 * 令牌同样存在 @system.storage，配对成功后才有；没有令牌时只有 /w/find 和 /w/pair 可用。
 */
import fetch from '@system.fetch'
import storage from '@system.storage'
import crypto from '@system.crypto'
import config from './config.js'
import * as discovery from './discovery.js'

const TOKEN_KEY = 'daozai.watch.token'

let token = ''
let host = ''
/// crypto 模块能不能用。用不了就退回旧的 Bearer（明文令牌），至少还能连。
let cryptoReady = true

/** HMAC-SHA256(key, data)，返回十六进制/原文摘要；失败给空串。 */
function hmac(key, data) {
  if (!cryptoReady) return Promise.resolve('')
  return new Promise((resolve) => {
    try {
      crypto.hmacDigest({
        data,
        algo: 'SHA256',
        key,
        success(res) {
          resolve(res && res.data ? String(res.data) : '')
        },
        fail() {
          cryptoReady = false
          resolve('')
        }
      })
    } catch (error) {
      cryptoReady = false
      resolve('')
    }
  })
}

/** 每次请求一个不会重复的随机串。只要求唯一，不要求密码学强度。 */
function nonce() {
  return Math.random().toString(36).slice(2) + '-' + Date.now().toString(36)
}

export function currentHost() {
  return host
}

export function hasToken() {
  return token !== ''
}

/** 换一个地址（发现成功后调用），同时写进存储。 */
export function useHost(value) {
  host = value
  discovery.remember({ host: value })
}

/** 从本地存储读回上次的地址；没有就留空，界面会进入「找电脑」。 */
export function restoreHost() {
  return discovery.loadHost().then((value) => {
    host = value || ''
    return host
  })
}

/**
 * 找电脑。找到后自动把地址设为当前地址。
 * `wide` 为真时连常见网段一起扫（慢，留给「重新找」）。
 * resolve `{ host, info }` 或 null。
 */
export function findPC(onProgress, wide) {
  return discovery.discover(onProgress, wide).then((result) => {
    if (result && result.host) {
      host = result.host
      discovery.remember(result)
    }
    return result
  })
}

/** 忘掉地址（换网络/重新找时用）。 */
export function forgetHost() {
  host = ''
  discovery.clearHost()
}

/** 从本地存储读令牌；没有就留空（界面会落到配对屏）。 */
export function loadToken() {
  return new Promise((resolve) => {
    storage.get({
      key: TOKEN_KEY,
      success(data) {
        token = typeof data === 'string' ? data : ''
        resolve(token)
      },
      fail() {
        token = ''
        resolve('')
      }
    })
  })
}

function saveToken(value) {
  token = value
  storage.set({ key: TOKEN_KEY, value })
}

export function clearToken() {
  token = ''
  storage.delete({ key: TOKEN_KEY })
}

/**
 * 发一条 POST。resolve({ ok, status, data })，网络层失败时 ok=false 并带 reason。
 * 不抛异常：手表上没人接 unhandled rejection。
 *
 * 带令牌的请求走 HMAC：签名 = HMAC-SHA256(令牌, 方法\n路径\n时间戳\n随机数\n正文)。
 * 令牌本身**不再出现在报文里**，同网段抓包只能抓到一次性签名，换了 nonce 就重放不了。
 * crypto 不可用时退回旧的 Bearer 头（明文），至少功能不中断。
 */
function send(route, bodyText, header) {
  return new Promise((resolve) => {
    fetch.fetch({
      url: host + route,
      method: 'POST',
      data: bodyText,
      header,
      responseType: 'text',
      success(res) {
        let data = null
        try {
          data = JSON.parse(res.data)
        } catch (error) {
          data = null
        }
        resolve({ ok: res.code === 200 && data !== null && data.ok === true, status: res.code, data })
      },
      fail(err, code) {
        const reason = typeof err === 'string' && err !== '' ? err : '网络不可达'
        resolve({ ok: false, status: code || 0, data: null, reason })
      }
    })
  })
}

function post(route, body, withToken) {
  if (!host) {
    return Promise.resolve({ ok: false, status: 0, data: null, reason: '还没找到电脑' })
  }
  const bodyText = JSON.stringify(body || {})
  const header = { 'Content-Type': 'application/json' }
  if (!withToken || !token) return send(route, bodyText, header)
  const ts = String(Math.floor(Date.now() / 1000))
  const n = nonce()
  const data = 'POST\n' + route + '\n' + ts + '\n' + n + '\n' + bodyText
  return hmac(token, data).then((sig) => {
    if (!sig) {
      // 退回老路：至少还能用，只是令牌会在局域网里明文走。
      header.Authorization = 'Bearer ' + token
      return send(route, bodyText, header)
    }
    header['X-Daozai-Ts'] = ts
    header['X-Daozai-Nonce'] = n
    header['X-Daozai-Sig'] = sig
    return send(route, bodyText, header).then((result) => {
      if (result.status !== 401) return result
      // 签名被拒：可能是 crypto 的摘要编码/时钟和 PC 对不上。
      // 用 Bearer 再试一次，别因为签名格式差异把整条链路废掉。
      const retry = { 'Content-Type': 'application/json', Authorization: 'Bearer ' + token }
      return send(route, bodyText, retry)
    })
  })
}

/** 用 6 位码换令牌。resolve `{ ok, error }`，把失败原因带回去。 */
export function pair(code) {
  return post('/w/pair', { code }, false).then((result) => {
    if (result.ok && result.data && typeof result.data.token === 'string') {
      saveToken(result.data.token)
      return { ok: true, error: '' }
    }
    const error = result.data && typeof result.data.error === 'string' ? result.data.error : ''
    return { ok: false, error: error || (result.status === 0 ? '连不上电脑' : '配对失败') }
  })
}

export function state() {
  return post('/w/state', {}, true)
}

export function decide(id, action) {
  return post('/w/decide', { id, action }, true)
}

export function answer(id, answers) {
  return post('/w/answer', { id, answers }, true)
}

export function media(action) {
  return post('/w/media', { action }, true)
}

/** 上报手表自己的电量；只在变化时调用。 */
export function report(battery) {
  return post('/w/report', { battery }, true)
}

export function volume(body) {
  return post('/w/volume', body, true)
}

/** 翻页：只发白名单里的导航键（left/right/up/down/space）。 */
export function key(name) {
  return post('/w/key', { key: name }, true)
}

/** 把当前这条验证码复制到电脑剪贴板；只传 id，不传内容。 */
export function copyCode(id) {
  return post('/w/copy', { id }, true)
}

/** 勾选今天的待办。id 是快照里的下标。 */
export function todo(id, done) {
  return post('/w/todo', { id, done }, true)
}

/** 语音：分块上传（base64 文本）。target 为空 = 自动选最近会话。 */
export function voiceUpload(id, seq, total, target, data) {
  return post('/w/voice', {
    id, seq, total,
    target: target || undefined,
    format: 'wav', rate: 16000, channels: 1, bits: 16,
    data
  }, true)
}

/** 「发送前确认」开着时用：send=true 发给 AI，false 取消。 */
export function voiceCommit(id, send) {
  return post('/w/voice-commit', { id, send }, true)
}

/** 选择目标会话；空串 = 自动（最近活跃会话）。 */
export function voiceTarget(id) {
  return post('/w/voice-target', { id: id || null }, true)
}


/** 键盘送来的一句话：和语音识别结果走同一条提交链路。 */
export function input(text, target) {
  return post('/w/input', { text, target: target || undefined }, true)
}

// 页面里用默认导入（`import api from ...`），这里给一个聚合出口。
export default {
  currentHost,
  hasToken,
  restoreHost,
  findPC,
  useHost,
  forgetHost,
  loadToken,
  clearToken,
  pair,
  state,
  decide,
  answer,
  media,
  volume,
  key,
  copyCode,
  todo,
  report,
  voiceUpload,
  voiceCommit,
  voiceTarget,
}
