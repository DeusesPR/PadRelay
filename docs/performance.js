// Keep the one-player medians readable without JavaScript or the CSV.
async function enableRuns() {
  const response = await fetch('benchmarks/relay.csv')
  if (!response.ok) return
  const [header, ...lines] = (await response.text()).trim().split(/\r?\n/)
  const columns = header.split(',')
  const rows = lines.map(line => {
    const values = line.split(',')
    return Object.fromEntries(columns.map((key, i) =>
      [key, key === 'phase' ? values[i] : Number(values[i])]))
  })
  const node = id => document.getElementById(id)
  const phases = ['disconnected', 'connected', 'active', 'connected4', 'active4']
  const fields = ['core_pct', 'p50_ns', 'p95_ns', 'p99_ns', 'read50_ns', 'read95_ns',
    'max_ns', 'system_pct', 'available_start_mib', 'available_end_mib', 'max_late_ns',
    'read99_ns', 'readmax_ns', 'read_ge_1ms', 'read_ge_4ms', 'edges', 'rss_bytes', 'private_bytes']
  const runs = Array.from(node('trial').options).slice(1).map(option => {
    const byPhase = {}
    for (const phase of phases) {
      const row = rows.find(r => r.phase === phase && r.run === Number(option.value))
      if (!row || !fields.every(name => Number.isFinite(row[name]) && row[name] >= 0)) return null
      byPhase[phase] = row
    }
    return byPhase
  })
  if (runs.includes(null)) return

  function bar(id, value, max, decimals, unit) {
    const result = node(id)
    result.textContent = value.toFixed(decimals) + unit
    result.style.setProperty('--length', Math.min(100, value / max * 100) + '%')
  }

  function update() {
    const selected = runs[node('trial').selectedIndex - 1]
    const four = node('pads').value === '4'
    const suffix = four ? '4' : ''
    function read(phase, key) {
      if (phase !== 'disconnected') phase += suffix
      if (selected) return selected[phase][key]
      const values = runs.map(r => r[phase][key]).sort((a, b) => a - b)
      return values[Math.floor(values.length / 2)]
    }
    const active = key => read('active', key)
    const panel = node('relay')
    node('rate').textContent = four ? '4,000 events/s' : '1,000 events/s'
    for (const phase of ['disconnected', 'connected', 'active']) {
      bar(phase, read(phase, 'core_pct'), Number(panel.dataset.cpu), 2, '%')
    }
    // A slow run can span milliseconds. Label the right-hand scale explicitly.
    const scale = Math.max(100, Math.ceil(active('read99_ns') / 100000) * 100)
    node('read-mid').textContent = scale / 2 + ' µs'
    node('read-end').textContent = scale + ' µs'
    for (const p of [50, 95, 99]) {
      bar('p' + p, active('p' + p + '_ns') / 1000, Number(panel.dataset.us), 1, ' µs')
      bar('read' + p, active('read' + p + '_ns') / 1000, scale, 1, ' µs')
    }
    for (const key of ['rss', 'private']) {
      node(key).textContent = (active(key + '_bytes') / 1048576).toFixed(1) + ' MiB'
    }
    // Show actual outliers over the entire selection, including all five runs.
    const samples = selected ? [selected] : runs
    const results = samples.map(r => r['active' + suffix])
    const sum = field => results.reduce((total, r) => total + r[field], 0).toLocaleString('en-US')
    const worst = Math.max(...results.map(r => r.readmax_ns))
    const available = results.flatMap(r => [r.available_start_mib, r.available_end_mib])
    node('host-load').textContent = active('system_pct').toFixed(1) + '%'
    node('free-ram').textContent = [Math.min(...available), Math.max(...available)]
      .map(n => n.toLocaleString('en-US')).join(' to ') + ' MiB'
    node('start-late').textContent = (Math.max(...results.map(r => r.max_late_ns)) / 1e6).toFixed(2) + ' ms'
    node('observed').textContent = sum('edges')
    const allWithin = results.every(r => r.read_ge_1ms === 0)
    node('within').hidden = !allWithin
    node('over').hidden = allWithin
    node('slow').textContent = sum('read_ge_1ms')
    node('late').textContent = sum('read_ge_4ms')
    node('mapping-worst').textContent = (Math.max(...results.map(r => r.max_ns)) / 1e6).toFixed(4) + ' ms'
    node('worst').textContent = (worst / 1e6).toFixed(4) + ' ms'
    node('scope').textContent = selected ? 'This run' : 'All five runs'
  }
  for (const menu of document.querySelectorAll('.runs select')) menu.onchange = update
  update()
  node('options').hidden = false
}

enableRuns().catch(() => {})
