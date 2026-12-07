/**
 * 和岛仔手表通道说话的最小封装：找电脑、配对、取状态、发指令。
 *
 * 地址不写死：由 `discovery.js` 找到之后存进 @system.storage，
 * 这里只负责记住「当前用哪个地址」并拼路由。
 * 令牌同样存在 @system.storage，配对成功后才有；没有令牌时只有 /w/find 和 /w/pair 可用。
 */
import fetch from '@system.fetch'
import storage from '@system.storage'
import config from './config.js'
import * as discovery from './discovery.js'

const TOKEN_KEY = 'daozai.watch.token'

let token = ''
let host = ''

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
 */
function post(route, body, withToken) {
  return new Promise((resolve) => {
    if (!host) {
      resolve({ ok: false, status: 0, data: null, reason: '还没找到电脑' })
      return
    }
    const header = { 'Content-Type': 'application/json' }
    if (withToken && token) header.Authorization = 'Bearer ' + token
    fetch.fetch({
      url: host + route,
      method: 'POST',
      data: JSON.stringify(body || {}),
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

/** 用 6 位码换令牌。 */
export function pair(code) {
  return post('/w/pair', { code }, false).then((result) => {
    if (result.ok && result.data && typeof result.data.token === 'string') {
      saveToken(result.data.token)
      return true
    }
    return false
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
  report,
}
