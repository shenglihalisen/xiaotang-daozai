/**
 * 和岛仔手表通道说话的最小封装：配对、取状态、发指令。
 *
 * 令牌存在 @system.storage 里，配对成功后才有；没有令牌时只有 /w/pair 可用。
 */
import fetch from '@system.fetch'
import storage from '@system.storage'
import config from './config.js'

const TOKEN_KEY = 'daozai.watch.token'

let token = ''

export function host() {
  return config.host
}

export function hasToken() {
  return token !== ''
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
    const header = { 'Content-Type': 'application/json' }
    if (withToken && token) header.Authorization = 'Bearer ' + token
    fetch.fetch({
      url: config.host + route,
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
  host,
  hasToken,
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
