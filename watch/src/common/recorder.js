/**
 * 录音适配层 —— 按 Vela 官方文档的 @system.record / @system.file 接口写：
 *   record.start({duration, sampleRate, numberOfChannels, encodeBitRate, format, success(uri), fail})
 *   record.stop()
 *   file.readArrayBuffer({uri, success(data.buffer), fail})
 * 文档：https://iot.mi.com/vela/quickapp/zh/features/system/record.html
 *       https://iot.mi.com/vela/quickapp/zh/features/data/file.html
 *
 * 注意：官方支持明细表里 REDMI Watch 6「不支持」录音（只有 Xiaomi Watch S5 支持）。
 * 所以真机上拿不到 record 时 supported()=false，语音页会显示「这台手表不支持录音」。
 */
let record = null
let file = null
try {
  // eslint-disable-next-line global-require
  record = require('@system.record')
} catch (error) {
  record = null
}
try {
  // eslint-disable-next-line global-require
  file = require('@system.file')
} catch (error) {
  file = null
}

let session = null

export function supported() {
  return !!(record && typeof record.start === 'function' && file && typeof file.readArrayBuffer === 'function')
}

/** 开始录音。返回 false：不支持 / 启动异常 / 正在录音（205）。 */
export function start() {
  if (!supported()) return false
  if (session) return false
  session = { uri: '', error: '', timer: null }
  try {
    record.start({
      duration: 30000,
      sampleRate: 16000,
      numberOfChannels: 1,
      encodeBitRate: 256000,
      format: 'wav',
      success(data) {
        if (!session) return
        session.uri = data && typeof data.uri === 'string' ? data.uri : ''
      },
      fail(data, code) {
        if (!session) return
        session.uri = ''
        session.error = (typeof data === 'string' && data) || ('录音失败（' + code + '）')
      }
    })
  } catch (error) {
    session = null
    return false
  }
  return true
}

function readBytes(uri) {
  return new Promise((resolve) => {
    if (!file || typeof file.readArrayBuffer !== 'function' || !uri) {
      resolve(null)
      return
    }
    try {
      file.readArrayBuffer({
        uri,
        success(data) {
          const buf = data && data.buffer ? data.buffer : null
          if (!buf) { resolve(null); return }
          try { resolve(new Uint8Array(buf).buffer) } catch (error) { resolve(null) }
        },
        fail() { resolve(null) }
      })
    } catch (error) {
      resolve(null)
    }
  })
}

/**
 * 停止录音并把文件读成 ArrayBuffer（WAV 文件字节，头部由 recorder 生成）。
 * 取不到时 resolve(null)。
 */
export function stop() {
  return new Promise((resolve) => {
    const pending = session
    if (!record || !pending) {
      resolve(null)
      return
    }
    const started = Date.now()
    const check = () => {
      if (session !== pending) {
        clearInterval(pending.timer)
        resolve(null)
        return
      }
      if (pending.uri) {
        session = null
        clearInterval(pending.timer)
        readBytes(pending.uri).then(resolve)
        return
      }
      if (pending.error || Date.now() - started > 4000) {
        session = null
        clearInterval(pending.timer)
        resolve(null)
      }
    }
    pending.timer = setInterval(check, 80)
    try {
      record.stop()
    } catch (error) {
      // 忽略：success 回调仍可能带回 uri
    }
  })
}

/** 取消录音（切页 / 离开时用）。 */
export function cancel() {
  const pending = session
  session = null
  if (pending && pending.timer) clearInterval(pending.timer)
  try {
    if (record && typeof record.stop === 'function') record.stop()
  } catch (error) {
    // 忽略
  }
}
