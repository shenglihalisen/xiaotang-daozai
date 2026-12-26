/**
 * 找电脑：地址不写死，按下面的顺序试。
 *
 *   1. 上次连上的地址（存在 @system.storage，最快，1 次请求）
 *   2. `<电脑名>.local`（Windows 自带 mDNS，IP 变了也能解析；首次连上后记住名字）
 *   3. 扫上次那个 /24（换 IP 但没换网段，最常见）
 *   4. 扫常见 /24（换了路由器/网段，最慢，只在「重新找」时做）
 *
 * Vela 的 `fetch` 没有超时参数，连一个不存在的地址会一直挂到 TCP 超时，
 * 所以每个探测都用 Promise.race 自己掐时间。被掐掉的那次请求不会取消，
 * 但它迟早会自己失败，不影响结果。
 */
import fetch from '@system.fetch'
import storage from '@system.storage'
import config from './config.js'

const HOST_KEY = 'daozai.watch.host'
const NAME_KEY = 'daozai.watch.name'

/** 把 fetch 包成「最多等 ms 毫秒」的 Promise，永远 resolve，不 reject。 */
function fetchWithTimeout(url, ms) {
  const request = new Promise((resolve) => {
    fetch.fetch({
      url,
      method: 'POST',
      data: '{}',
      header: { 'Content-Type': 'application/json' },
      responseType: 'text',
      success(res) {
        resolve(res)
      },
      fail() {
        resolve(null)
      }
    })
  })
  const timeout = new Promise((resolve) => {
    setTimeout(() => resolve(null), ms)
  })
  return Promise.race([request, timeout])
}

/** 问一个地址「你是不是岛仔」。是就返回它报的信息。 */
export function probe(host, ms) {
  const wait = ms || config.probeTimeout
  return fetchWithTimeout(host + '/w/find', wait).then((res) => {
    if (!res || res.code !== 200) return null
    let data = null
    try {
      data = typeof res.data === 'string' ? JSON.parse(res.data) : res.data
    } catch (error) {
      return null
    }
    if (!data || data.ok !== true || data.app !== 'daozai') return null
    return data
  })
}

/** 读上次成功的地址与电脑名。 */
export function loadHost() {
  return new Promise((resolve) => {
    storage.get({
      key: HOST_KEY,
      success(data) {
        resolve(typeof data === 'string' ? data : '')
      },
      fail() {
        resolve('')
      }
    })
  })
}

function loadName() {
  return new Promise((resolve) => {
    storage.get({
      key: NAME_KEY,
      success(data) {
        resolve(typeof data === 'string' ? data : '')
      },
      fail() {
        resolve('')
      }
    })
  })
}

/** 记住这次连上的是哪台电脑，下次可以先用 `<名字>.local` 试。 */
export function remember(hit) {
  if (!hit || !hit.host) return
  storage.set({ key: HOST_KEY, value: hit.host })
  const name = hit.info && hit.info.name ? String(hit.info.name) : ''
  if (name) storage.set({ key: NAME_KEY, value: name })
}

export function clearHost() {
  storage.delete({ key: HOST_KEY })
  storage.delete({ key: NAME_KEY })
}

/** 从 `http://192.168.5.200:47840` 里取出 `192.168.5`；取不到就返回空串。 */
function prefixOf(host) {
  const match = /^https?:\/\/(\d+)\.(\d+)\.(\d+)\.\d+/.exec(host || '')
  if (!match) return ''
  return match[1] + '.' + match[2] + '.' + match[3]
}

/**
 * 扫一个 /24。命中就 resolve `{host, info}`，扫完没有就 resolve null。
 */
function scanPrefix(prefix) {
  return new Promise((resolve) => {
    let next = 1
    let live = 0
    let settled = false

    const finish = (result) => {
      if (settled) return
      settled = true
      resolve(result)
    }

    const launch = () => {
      if (settled) return
      if (next > 254) {
        if (live === 0) finish(null)
        return
      }
      const host = 'http://' + prefix + '.' + next + ':' + config.port
      next += 1
      live += 1
      probe(host).then((info) => {
        live -= 1
        if (info) {
          finish({ host, info })
          return
        }
        launch()
        if (next > 254 && live === 0) finish(null)
      })
      launch()
    }

    const start = Math.min(config.scanConcurrency, 254)
    for (let i = 0; i < start; i += 1) launch()
  })
}

/**
 * 开始找。`onProgress(text)` 用来更新界面上的提示。
 * `wide` 为真时才扫全部常见网段（慢），平时只扫上次那个 /24。
 * resolve `{ host, info }` 或 null。
 */
export function discover(onProgress, wide) {
  const say = (text) => {
    if (onProgress) onProgress(text)
  }

  // 固定地址模式（小蛋糕 2026-12-26）：只试 config.hosts 里列出的电脑 IP，不做 mDNS/网段扫描/缓存。
  if (config.hosts && config.hosts.length) {
    say('正在找电脑…（固定地址）')
    let chain = Promise.resolve(null)
    config.hosts.forEach((host) => {
      chain = chain.then((found) => {
        if (found) return found
        return probe(host, 1500).then((info) => (info ? { host, info } : null))
      })
    })
    return chain
  }

  // 配置里写死了就直接用（调试/临时固定用）。
  if (config.host) {
    return probe(config.host).then((info) => (info ? { host: config.host, info } : null))
  }

  return Promise.all([loadHost(), loadName()]).then((both) => {
    const cached = both[0]
    const name = both[1]

    // 1. 上次的地址。
    const first = cached
      ? probe(cached).then((info) => (info ? { host: cached, info } : null))
      : Promise.resolve(null)

    return first.then((hit) => {
      if (hit) return hit

      // 2. `<电脑名>.local`。Windows 自带 mDNS 应答，IP 变了也能解析。
      //    电脑名可能是中文，中文放进 URL 在手表上多半解析不了，所以只试 ASCII 名。
      say('正在找电脑…')
      const names = []
      if (name && /^[A-Za-z0-9-]+$/.test(name)) names.push(name + '.local')
      config.names.forEach((item) => {
        if (names.indexOf(item) < 0) names.push(item)
      })
      let chain = Promise.resolve(null)
      names.forEach((item) => {
        chain = chain.then((found) => {
          if (found) return found
          const host = 'http://' + item + ':' + config.port
          return probe(host, 1500).then((info) => (info ? { host, info } : null))
        })
      })

      return chain.then((found) => {
        if (found) return found

        // 3+. 扫网段。先扫上次的 /24；`wide` 时再扫常见网段。
        const prefixes = []
        const lastPrefix = prefixOf(cached)
        if (lastPrefix) prefixes.push(lastPrefix)
        if (wide) {
          config.prefixes.forEach((prefix) => {
            if (prefixes.indexOf(prefix) < 0) prefixes.push(prefix)
          })
        }

        let index = 0
        let scanning = Promise.resolve(null)
        prefixes.forEach((prefix) => {
          scanning = scanning.then((hit2) => {
            if (hit2) return hit2
            index += 1
            say('正在找电脑… ' + index + '/' + prefixes.length)
            return scanPrefix(prefix)
          })
        })
        return scanning
      })
    })
  })
}
