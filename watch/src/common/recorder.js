/**
 * 录音适配层。
 *
 * Vela 交接文档（D:\vela_docs）里没有收录录音接口，@system.record 在 Redmi Watch 6 上
 * 是否可用还没在真机上验证（见 docs/watch-voice-plan.md 的 P0）。所以这里做能力探测：
 * 拿不到就 supported() = false，语音页显示「这台手表不支持录音」，不影响其它页面。
 *
 * 约定：start() 开始录；stop() 返回 Promise<ArrayBuffer|null>；数据统一成字节，
 * 页面负责补 WAV 头、base64 分块上传。
 */
let api = null
try {
  // eslint-disable-next-line global-require
  api = require('@system.record')
} catch (error) {
  api = null
}

let session = null

export function supported() {
  return !!(api && typeof api.start === 'function')
}

function bytesOf(value) {
  if (!value) return null
  if (value instanceof ArrayBuffer) return value
  if (typeof ArrayBuffer !== 'undefined' && ArrayBuffer.isView && ArrayBuffer.isView(value)) {
    return value.buffer.slice(value.byteOffset, value.byteOffset + value.byteLength)
  }
  if (value.data) return bytesOf(value.data)
  if (value.result) return bytesOf(value.result)
  if (value.buffer) return bytesOf(value.buffer)
  if (value.audio) return bytesOf(value.audio)
  return null
}

/** 开始录音。返回 false 表示这台设备不支持或启动失败。 */
export function start(onData, onError) {
  if (!supported()) return false
  session = { data: null, error: '', onData, onError }
  try {
    api.start({
      duration: 30000,
      sampleRate: 16000,
      sample_rate: 16000,
      channels: 1,
      channel: 1,
      format: 'wav',
      success(data) {
        if (!session) return
        session.data = bytesOf(data)
      },
      fail(data, code) {
        if (!session) return
        session.error = (typeof data === 'string' && data) || ('录音失败（' + code + '）')
        if (typeof session.onError === 'function') session.onError(session.error)
      }
    })
  } catch (error) {
    session = null
    return false
  }
  return true
}

/** 停止录音，取回字节。没有数据时 resolve(null)。 */
export function stop() {
  return new Promise((resolve) => {
    const pending = session
    if (!api || !pending) {
      session = null
      resolve(null)
      return
    }
    let settled = false
    const finish = (value) => {
      if (settled) return
      settled = true
      session = null
      resolve(bytesOf(value) || pending.data || null)
    }
    try {
      const returned = typeof api.stop === 'function' ? api.stop() : null
      if (returned && typeof returned.then === 'function') {
        returned.then(finish, () => finish(null))
        return
      }
      if (returned && bytesOf(returned)) {
        finish(returned)
        return
      }
      // 有些实现是 stop 之后由 start 的 success 回调给数据，给一点时间。
      setTimeout(() => finish(pending.data), 900)
    } catch (error) {
      finish(null)
    }
  })
}

/** 取消录音（切页 / 离开时用）。 */
export function cancel() {
  session = null
  try {
    if (api && typeof api.stop === 'function') {
      const returned = api.stop()
      if (returned && typeof returned.catch === 'function') returned.catch(() => {})
    }
  } catch (error) {
    // 忽略：取消失败不影响页面
  }
}
