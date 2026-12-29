// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: Copyright (c) 2026 cmdwedge

//! Embedded Web Dashboard assets (HTML5, CSS, and vanilla JavaScript).
//! Completely self-contained with zero external CDN dependencies.

pub const INDEX_HTML: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="UTF-8">
  <meta name="viewport" content="width=device-width, initial-scale=1.0">
  <title>AOOSTAR WTR Max - Display Control</title>
  <script>
    // Set the theme before the page is drawn. It is a preference of this browser, not of the server.
    const THEME_KEY = 'aoostar-display-theme';
    const systemLight = window.matchMedia('(prefers-color-scheme: light)');
    let theme = 'system';
    try {
      const stored = localStorage.getItem(THEME_KEY);
      if (stored === 'light' || stored === 'dark') theme = stored;
    } catch (e) { /* storage is blocked: the selection is only used until the page is closed */ }

    function applyTheme() {
      const light = theme === 'light' || (theme === 'system' && systemLight.matches);
      document.documentElement.dataset.theme = light ? 'light' : 'dark';
    }

    function setTheme(value) {
      theme = value;
      applyTheme();
      try { localStorage.setItem(THEME_KEY, value); } catch (e) { /* see above */ }
    }

    systemLight.addEventListener('change', applyTheme);
    applyTheme();
  </script>
  <style>
    :root {
      color-scheme: dark;
      --bg: #0b0f19;
      --card-bg: rgba(22, 27, 34, 0.85);
      --card-border: #30363d;
      --text: #f0f6fc;
      --text-muted: #8b949e;
      --cyan: #00e5ff;
      --cyan-glow: rgba(0, 229, 255, 0.25);
      --orange: #ff9100;
      --orange-glow: rgba(255, 145, 0, 0.25);
      --green: #2ea043;
      --green-glow: rgba(46, 160, 67, 0.25);
      --red: #f85149;
      --cyan-tint: rgba(0, 229, 255, 0.12);
      --btn-bg: #21262d;
      --btn-hover-bg: #30363d;
      --btn-hover-border: #8b949e;
      --input-bg: #0d1117;
      --item-bg: #101520;
      --slider-off: #30363d;
      --save-bar-bg: rgba(22, 27, 34, 0.95);
      --save-bar-shadow: rgba(0, 0, 0, 0.7);
      --bezel-shadow: rgba(0, 0, 0, 0.6);
      --radius: 12px;
    }
    :root[data-theme="light"] {
      color-scheme: light;
      --bg: #eef1f5;
      --card-bg: #ffffff;
      --card-border: #d0d7de;
      --text: #1f2328;
      --text-muted: #57606a;
      --cyan: #006a85;
      --cyan-glow: rgba(0, 106, 133, 0.2);
      --orange: #9a3f00;
      --orange-glow: rgba(255, 145, 0, 0.18);
      --green: #116329;
      --green-glow: rgba(46, 160, 67, 0.16);
      --red: #cf222e;
      --cyan-tint: rgba(0, 106, 133, 0.1);
      --btn-bg: #f6f8fa;
      --btn-hover-bg: #e7ebef;
      --btn-hover-border: #8c959f;
      --input-bg: #ffffff;
      --item-bg: #f6f8fa;
      --slider-off: #848d97;
      --save-bar-bg: rgba(255, 255, 255, 0.95);
      --save-bar-shadow: rgba(31, 35, 40, 0.2);
      --bezel-shadow: rgba(31, 35, 40, 0.3);
    }
    * { box-sizing: border-box; margin: 0; padding: 0; }
    body {
      background: var(--bg);
      color: var(--text);
      font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, Helvetica, Arial, sans-serif;
      min-height: 100vh;
      padding: 24px;
      display: flex;
      flex-direction: column;
      align-items: center;
    }
    .container {
      width: 100%;
      max-width: 1060px;
      display: flex;
      flex-direction: column;
      gap: 24px;
    }
    header {
      display: flex;
      flex-wrap: wrap;
      gap: 12px 24px;
      justify-content: space-between;
      align-items: center;
      padding: 16px 24px;
      background: var(--card-bg);
      border: 1px solid var(--card-border);
      border-radius: var(--radius);
      backdrop-filter: blur(12px);
    }
    .brand-logo {
      height: 22px;
      width: auto;
      display: block;
    }
    /* The logo is white */
    :root[data-theme="light"] .brand-logo {
      height: 38px;
      padding: 8px 12px;
      background: #161b22;
      border-radius: 8px;
    }
    .brand-divider {
      width: 1px;
      height: 26px;
      background: var(--card-border);
    }
    .time-picker-row {
      display: flex;
      align-items: center;
      gap: 6px;
    }
    .time-picker-row select {
      padding: 8px 6px;
      text-align: center;
    }
    .time-colon {
      color: var(--text-muted);
      font-weight: 700;
    }
    .abbrev-table {
      width: 100%;
      border-collapse: collapse;
      font-size: 12px;
    }
    .abbrev-table th, .abbrev-table td {
      text-align: left;
      padding: 6px 8px;
      border-bottom: 1px solid var(--card-border);
    }
    .abbrev-table th {
      color: var(--text-muted);
      font-weight: 600;
    }
    .abbrev-table code {
      color: var(--cyan);
      font-weight: 700;
    }
    .section-heading {
      font-size: 12px;
      text-transform: uppercase;
      letter-spacing: 1px;
      color: var(--text-muted);
      font-weight: 700;
      margin: 24px 0 12px 4px;
    }
    .brand {
      display: flex;
      align-items: center;
      gap: 14px;
    }
    .logo-badge {
      background: linear-gradient(135deg, var(--cyan), #0072ff);
      color: #000;
      font-weight: 800;
      font-size: 14px;
      padding: 6px 12px;
      border-radius: 8px;
      letter-spacing: 1px;
    }
    h1 { font-size: 20px; font-weight: 600; }
    .header-controls {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: 12px;
    }
    .header-controls select {
      width: auto;
      padding: 6px 10px;
      font-size: 13px;
    }
    .status-badge {
      display: flex;
      align-items: center;
      gap: 8px;
      font-size: 13px;
      color: var(--green);
      background: var(--green-glow);
      padding: 6px 14px;
      border-radius: 20px;
      font-weight: 600;
    }
    .status-badge.sleeping {
      color: var(--orange);
      background: var(--orange-glow);
    }
    .status-badge.sleeping .pulse-dot {
      background: var(--orange);
      box-shadow: 0 0 8px var(--orange);
    }
    .pulse-dot {
      width: 8px;
      height: 8px;
      border-radius: 50%;
      background: var(--green);
      box-shadow: 0 0 8px var(--green);
      animation: pulse 2s infinite;
    }
    @keyframes pulse {
      0% { transform: scale(0.95); opacity: 0.8; }
      50% { transform: scale(1.2); opacity: 1; }
      100% { transform: scale(0.95); opacity: 0.8; }
    }

    /* Preview Section */
    .preview-card {
      background: var(--card-bg);
      border: 1px solid var(--card-border);
      border-radius: var(--radius);
      padding: 24px;
      display: flex;
      flex-direction: column;
      align-items: center;
      gap: 18px;
    }
    .lcd-bezel {
      background: #000;
      border: 4px solid #22272e;
      border-radius: 14px;
      padding: 6px;
      box-shadow: 0 12px 32px var(--bezel-shadow), 0 0 16px var(--cyan-glow);
      width: 100%;
      max-width: 960px;
      aspect-ratio: 960 / 376;
      display: flex;
      align-items: center;
      justify-content: center;
      overflow: hidden;
      position: relative;
    }
    .lcd-bezel img {
      width: 100%;
      height: 100%;
      object-fit: contain;
      display: block;
      border-radius: 8px;
      transition: opacity 0.3s ease;
    }
    .lcd-bezel.sleeping img {
      opacity: 0.35;
    }
    .sleep-overlay {
      position: absolute;
      top: 12px;
      right: 14px;
      background: rgba(11, 15, 25, 0.85);
      border: 1px solid #ff9100;
      color: #ff9100;
      font-size: 12px;
      font-weight: 700;
      padding: 5px 12px;
      border-radius: 16px;
      display: none;
    }
    .lcd-bezel.sleeping .sleep-overlay {
      display: block;
    }
    .preview-toolbar {
      display: flex;
      flex-wrap: wrap;
      gap: 12px;
      justify-content: center;
      width: 100%;
    }
    button, .btn {
      background: var(--btn-bg);
      color: var(--text);
      border: 1px solid var(--card-border);
      padding: 10px 18px;
      border-radius: 8px;
      font-size: 14px;
      font-weight: 600;
      cursor: pointer;
      display: inline-flex;
      align-items: center;
      gap: 8px;
      transition: all 0.2s ease;
    }
    button:hover, .btn:hover {
      background: var(--btn-hover-bg);
      border-color: var(--btn-hover-border);
      transform: translateY(-1px);
    }
    button.btn-primary {
      background: linear-gradient(135deg, #00b4d8, #0077b6);
      border-color: #0077b6;
      color: #fff;
    }
    button.btn-primary:hover {
      box-shadow: 0 0 12px var(--cyan-glow);
    }
    button.btn-amber {
      background: linear-gradient(135deg, #f77f00, #d62828);
      border-color: #d62828;
      color: #fff;
    }
    button.btn-amber:hover {
      box-shadow: 0 0 12px var(--orange-glow);
    }

    /* Grid Section */
    .grid {
      display: grid;
      grid-template-columns: repeat(auto-fit, minmax(min(320px, 100%), 1fr));
      gap: 24px;
    }
    .card {
      background: var(--card-bg);
      border: 1px solid var(--card-border);
      border-radius: var(--radius);
      padding: 24px;
      display: flex;
      flex-direction: column;
      gap: 20px;
    }
    .card-title {
      font-size: 16px;
      font-weight: 700;
      display: flex;
      align-items: center;
      gap: 10px;
      color: var(--cyan);
      border-bottom: 1px solid var(--card-border);
      padding-bottom: 12px;
    }
    .form-group {
      display: flex;
      flex-direction: column;
      gap: 8px;
    }
    .form-row {
      display: flex;
      justify-content: space-between;
      align-items: center;
    }
    label {
      font-size: 14px;
      font-weight: 500;
      color: var(--text);
    }
    .hint {
      font-size: 12px;
      color: var(--text-muted);
    }
    input[type="text"], input[type="time"], input[type="number"], select {
      background: var(--input-bg);
      border: 1px solid var(--card-border);
      color: var(--text);
      padding: 8px 14px;
      border-radius: 6px;
      font-size: 14px;
      width: 100%;
    }
    input:focus, select:focus {
      outline: none;
      border-color: var(--cyan);
      box-shadow: 0 0 8px var(--cyan-glow);
    }
    .toggle-switch {
      position: relative;
      display: inline-block;
      width: 44px;
      height: 24px;
    }
    .toggle-switch input { opacity: 0; width: 0; height: 0; }
    .slider {
      position: absolute; cursor: pointer; top: 0; left: 0; right: 0; bottom: 0;
      background-color: var(--slider-off);
      transition: .3s;
      border-radius: 24px;
    }
    .slider:before {
      position: absolute; content: ""; height: 18px; width: 18px; left: 3px; bottom: 3px;
      background-color: white;
      transition: .3s;
      border-radius: 50%;
    }
    input:checked + .slider { background-color: var(--cyan); }
    input:checked + .slider:before { transform: translateX(20px); }

    .checkbox-group {
      display: flex;
      flex-direction: column;
      gap: 10px;
    }
    .checkbox-item {
      display: flex;
      align-items: center;
      gap: 12px;
      background: var(--item-bg);
      padding: 10px 14px;
      border-radius: 8px;
      border: 1px solid var(--card-border);
      cursor: pointer;
    }
    .checkbox-item input { cursor: pointer; }

    .radio-group {
      display: flex;
      flex-direction: column;
      gap: 10px;
    }
    .radio-item {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: 12px;
      background: var(--item-bg);
      padding: 10px 14px;
      border-radius: 8px;
      border: 1px solid var(--card-border);
      cursor: pointer;
    }
    .radio-item-left {
      display: flex;
      align-items: center;
      gap: 12px;
    }
    .radio-item input[type="radio"] {
      accent-color: var(--cyan);
      cursor: pointer;
      width: 16px;
      height: 16px;
    }
    .radio-item select {
      width: auto;
      min-width: 155px;
      padding: 6px 10px;
    }
    .active-iface-tag {
      font-size: 12px;
      color: var(--cyan);
      background: var(--cyan-tint);
      padding: 3px 8px;
      border-radius: 10px;
      font-weight: 600;
    }
    .watchlist-box {
      display: flex;
      flex-direction: column;
      gap: 6px;
      max-height: 260px;
      overflow-y: auto;
      padding: 2px 6px 2px 2px;
    }
    .watchlist-item {
      display: flex;
      align-items: center;
      gap: 10px;
      background: var(--item-bg);
      padding: 8px 12px;
      border-radius: 8px;
      border: 1px solid var(--card-border);
      cursor: pointer;
      font-size: 13px;
      min-height: 36px;
      flex-shrink: 0;
    }
    .watchlist-item span {
      white-space: nowrap;
      overflow: hidden;
      text-overflow: ellipsis;
    }
    .watchlist-item input {
      accent-color: var(--cyan);
      cursor: pointer;
      flex-shrink: 0;
    }
    .watchlist-empty {
      font-size: 13px;
      color: var(--text-muted);
      background: var(--item-bg);
      border: 1px dashed var(--card-border);
      overflow-wrap: anywhere;
      border-radius: 8px;
      padding: 14px;
      line-height: 1.5;
    }

    /* Floating Save Bar */
    .save-bar {
      position: sticky;
      bottom: 24px;
      background: var(--save-bar-bg);
      border: 1px solid var(--cyan);
      box-shadow: 0 8px 24px var(--save-bar-shadow), 0 0 16px var(--cyan-glow);
      border-radius: var(--radius);
      padding: 14px 24px;
      display: flex;
      justify-content: space-between;
      align-items: center;
      backdrop-filter: blur(16px);
      z-index: 100;
    }
    .save-bar.saved {
      border-color: var(--card-border);
      box-shadow: 0 8px 24px var(--save-bar-shadow);
    }
    button:disabled, button:disabled:hover {
      opacity: 0.45;
      cursor: default;
      transform: none;
      box-shadow: none;
    }
    footer {
      display: flex;
      flex-wrap: wrap;
      gap: 6px 18px;
      justify-content: center;
      font-size: 12px;
      color: var(--text-muted);
    }
    footer a { color: var(--cyan); }
    .toast {
      color: var(--green);
      font-size: 14px;
      font-weight: 600;
      display: none;
    }

    /* Live Telemetry Chips */
    .stats-row {
      display: grid;
      grid-template-columns: repeat(auto-fit, minmax(130px, 1fr));
      gap: 12px;
    }
    .stat-chip {
      background: var(--input-bg);
      border: 1px solid var(--card-border);
      border-radius: 8px;
      padding: 10px;
      display: flex;
      flex-direction: column;
      gap: 4px;
    }
    .stat-chip .val {
      font-size: 16px;
      font-weight: 700;
      color: var(--cyan);
    }
    .stat-chip .lbl {
      font-size: 11px;
      color: var(--text-muted);
      text-transform: uppercase;
    }

    @media (max-width: 520px) {
      .brand { flex-wrap: wrap; }
      .brand-divider { display: none; }
    }
  </style>
</head>
<body>
  <div class="container">
    <header>
      <div class="brand">
        <img src="/api/logo.png" alt="AOOSTAR" class="brand-logo">
        <span class="brand-divider"></span>
        <div>
          <h1>WTR Max LCD Manager</h1>
          <p class="hint">Front Panel Monitor & Power Controller</p>
        </div>
      </div>
      <div class="header-controls">
        <div class="status-badge" id="status-badge">
          <span class="pulse-dot"></span>
          <span id="header-status">Daemon Online</span>
        </div>
        <select id="theme-select" aria-label="Color theme" title="Color theme of this page" onchange="setTheme(this.value)">
          <option value="system">System</option>
          <option value="light">Light</option>
          <option value="dark">Dark</option>
        </select>
      </div>
    </header>

    <!-- Live Preview Card -->
    <div class="preview-card">
      <div class="lcd-bezel" id="lcd-bezel">
        <img id="lcd-preview" src="/api/preview" alt="Live Front LCD Panel Preview" onerror="this.src='data:image/svg+xml;utf8,<svg xmlns=\'http://www.w3.org/2000/svg\' width=\'960\' height=\'376\' viewBox=\'0 0 960 376\'><rect width=\'960\' height=\'376\' fill=\'%230b0f19\'/><text x=\'50%25\' y=\'50%25\' font-family=\'sans-serif\' font-size=\'28\' fill=\'%238b949e\' dominant-baseline=\'middle\' text-anchor=\'middle\'>Display Backlight Asleep or Initializing...</text></svg>'">
        <div class="sleep-overlay" id="sleep-overlay">Backlight Off</div>
      </div>
      <div class="preview-toolbar">
        <button onclick="setPower('on')" class="btn-primary">Power On</button>
        <button onclick="setPower('off')" class="btn-amber">Power Off</button>
        <button onclick="setPower('auto')">Auto Mode</button>
        <button onclick="nextPanel()">Next Panel</button>
        <button onclick="refreshPreview()">Refresh Snapshot</button>
      </div>
    </div>

    <!-- Live Telemetry Quick View -->
    <div class="card">
      <div class="card-title">Live Server Telemetry</div>
      <div class="stats-row">
        <div class="stat-chip"><span class="lbl">LAN IP</span><span class="val" id="stat-ip">--</span></div>
        <div class="stat-chip"><span class="lbl">CPU Temp</span><span class="val" id="stat-cpu-temp">--</span></div>
        <div class="stat-chip"><span class="lbl">CPU Load</span><span class="val" id="stat-cpu-load">--</span></div>
        <div class="stat-chip"><span class="lbl">RAM Used</span><span class="val" id="stat-ram">--</span></div>
        <div class="stat-chip"><span class="lbl">Net Upload</span><span class="val" id="stat-up">--</span></div>
        <div class="stat-chip"><span class="lbl">Net Download</span><span class="val" id="stat-down">--</span></div>
        <div class="stat-chip"><span class="lbl">Array Used</span><span class="val" id="stat-array">--</span></div>
        <div class="stat-chip"><span class="lbl">Disks Status</span><span class="val" id="stat-standby">--</span></div>
        <div class="stat-chip"><span class="lbl">Docker</span><span class="val" id="stat-docker">--</span></div>
        <div class="stat-chip"><span class="lbl">VMs</span><span class="val" id="stat-vms">--</span></div>
      </div>
    </div>

    <!-- Settings Forms -->
    <form id="settings-form" onsubmit="saveSettings(event)">
      <div class="grid">
        <!-- Global Panel Settings Card -->
        <div class="card">
          <div class="card-title">Global Panel Settings</div>
          
          <div class="form-group">
            <label>Active Panels</label>
            <p class="hint">Choose which screens rotate on the front display:</p>
            <div class="checkbox-group">
              <label class="checkbox-item">
                <input type="checkbox" id="panel-1" value="1">
                <div><strong>Panel 1</strong>: System Overview (CPU, RAM, GPU, 10GbE Network)</div>
              </label>
              <label class="checkbox-item">
                <input type="checkbox" id="panel-2" value="2">
                <div><strong>Panel 2</strong>: Drive Temperatures (Storage, SSDs, HDDs with Standby)</div>
              </label>
              <label class="checkbox-item">
                <input type="checkbox" id="panel-3" value="3">
                <div><strong>Panel 3</strong>: Storage Capacities (Array Summary, SSD/HDD Usage)</div>
              </label>
              <label class="checkbox-item">
                <input type="checkbox" id="panel-4" value="4">
                <div><strong>Panel 4</strong>: Docker Overview (Summary + 8 Watchlist Slots)</div>
              </label>
              <label class="checkbox-item">
                <input type="checkbox" id="panel-5" value="5">
                <div><strong>Panel 5</strong>: Virtual Machines (Summary + 8 VM Slots)</div>
              </label>
            </div>
          </div>

          <div class="form-group">
            <div class="form-row">
              <label for="switch-time">Panel Rotation Interval</label>
              <span id="switch-time-val" style="color:var(--cyan); font-weight:700;">30s</span>
            </div>
            <input type="range" id="switch-time" min="5" max="120" step="5" value="30" oninput="document.getElementById('switch-time-val').textContent = this.value + 's'">
            <p class="hint">Seconds each active panel stays on screen before rotating.</p>
          </div>

          <div style="display:grid; grid-template-columns: 1fr 1fr; gap:12px;">
            <div class="form-group">
              <label for="temp-unit">Temperature Unit</label>
              <select id="temp-unit">
                <option value="C">Celsius (&deg;C)</option>
                <option value="F">Fahrenheit (&deg;F)</option>
              </select>
            </div>
            <div class="form-group">
              <label for="time-format">Time Format</label>
              <select id="time-format" onchange="onTimeFormatChanged()">
                <option value="24h">24-hour (14:35)</option>
                <option value="24h_sec">24-hour + sec (14:35:09)</option>
                <option value="12h">12-hour (2:35 PM)</option>
              </select>
            </div>
          </div>

          <div class="form-group">
            <label for="date-format">Date Format</label>
            <select id="date-format">
              <option value="DD/MM">DD/MM (26/12)</option>
              <option value="MM/DD">MM/DD (12/26)</option>
              <option value="DD/MM/YY">DD/MM/YY (26/12/26)</option>
              <option value="MM/DD/YY">MM/DD/YY (12/26/26)</option>
              <option value="YYYY-MM-DD">YYYY-MM-DD (2026-12-26)</option>
              <option value="DD MMM">DD MMM (26 Dec)</option>
            </select>
            <p class="hint">Applies to Panel 1 and syncs Night Mode sleep/wake pickers to 12h or 24h.</p>
          </div>
        </div>

        <!-- Power Management Card -->
        <div class="card">
          <div class="card-title">Screen Power &amp; Sleep Management</div>

          <div class="form-group">
            <div class="form-row">
              <label for="sleep-schedule">Night Mode / Sleep Schedule</label>
              <label class="toggle-switch">
                <input type="checkbox" id="sleep-schedule">
                <span class="slider"></span>
              </label>
            </div>
            <p class="hint" id="sleep-format-hint">Turn off LCD backlight during overnight hours (24-hour).</p>
            <div style="display:grid; grid-template-columns: 1fr 1fr; gap:12px; margin-top:8px;">
              <div>
                <label class="hint">Sleep At</label>
                <div class="time-picker-row">
                  <select id="sleep-start-h"></select>
                  <span class="time-colon">:</span>
                  <select id="sleep-start-m"></select>
                  <select id="sleep-start-ampm" style="display:none;"><option value="AM">AM</option><option value="PM">PM</option></select>
                </div>
              </div>
              <div>
                <label class="hint">Wake At</label>
                <div class="time-picker-row">
                  <select id="sleep-end-h"></select>
                  <span class="time-colon">:</span>
                  <select id="sleep-end-m"></select>
                  <select id="sleep-end-ampm" style="display:none;"><option value="AM">AM</option><option value="PM">PM</option></select>
                </div>
              </div>
            </div>
          </div>

          <div class="form-group" style="margin-top:12px;">
            <div class="form-row">
              <label for="sleep-standby">Sleep on HDD Spindown</label>
              <label class="toggle-switch">
                <input type="checkbox" id="sleep-standby">
                <span class="slider"></span>
              </label>
            </div>
            <p class="hint">Turn off LCD backlight when all array drives are in Standby.</p>
            <div class="form-row" style="margin-top:8px;">
              <span class="hint">Delay before sleeping:</span>
              <span id="standby-delay-val" style="color:var(--orange); font-weight:700;">5 min</span>
            </div>
            <input type="range" id="standby-delay" min="60" max="1800" step="60" value="300" oninput="document.getElementById('standby-delay-val').textContent = (this.value / 60) + ' min'">
          </div>

          <div class="form-group" style="margin-top:12px;">
            <label class="checkbox-item">
              <input type="checkbox" id="wake-disk" checked>
              <div><strong>Wake on Disk Activity</strong>: Wake screen when any array drive spins up</div>
            </label>
            <label class="checkbox-item" style="margin-top:8px;">
              <input type="checkbox" id="wake-net">
              <div><strong>Wake on Network Activity</strong>: Keep awake during heavy transfers</div>
            </label>
            <div class="form-row" style="margin-top:6px;">
              <span class="hint">Network wake threshold:</span>
              <span id="net-wake-mb-val" style="color:var(--cyan); font-weight:700;">5 MB/s</span>
            </div>
            <input type="range" id="net-wake-mb" min="1" max="100" step="1" value="5" oninput="document.getElementById('net-wake-mb-val').textContent = this.value + ' MB/s'">
          </div>
        </div>
      </div>

      <div class="section-heading">Per-Panel Settings</div>
      <div class="grid">
        <!-- Panel 1 Card -->
        <div class="card">
          <div class="card-title">Panel 1 &mdash; System Overview</div>
          <div class="form-group">
            <label>Network Interface</label>
            <div class="radio-group">
              <label class="radio-item">
                <div class="radio-item-left">
                  <input type="radio" name="net-mode" id="net-mode-auto" value="auto" checked>
                  <div>
                    <strong>Auto</strong>
                    <div class="hint">Track highest active 10GbE / LAN port</div>
                  </div>
                </div>
                <span class="active-iface-tag" id="auto-iface-badge">Active: --</span>
              </label>

              <div class="radio-item" onclick="document.getElementById('net-mode-pin').checked = true;">
                <label class="radio-item-left" for="net-mode-pin" style="cursor:pointer;">
                  <input type="radio" name="net-mode" id="net-mode-pin" value="pin">
                  <div>
                    <strong>Pin Interface</strong>
                    <div class="hint">Lock throughput &amp; IP to one adapter</div>
                  </div>
                </label>
                <select id="net-iface-select" onchange="document.getElementById('net-mode-pin').checked = true;">
                  <option value="br0">br0</option>
                  <option value="bond0">bond0</option>
                  <option value="eth0">eth0</option>
                  <option value="eth1">eth1</option>
                </select>
              </div>
            </div>
          </div>
        </div>

        <!-- Panel 2 Card -->
        <div class="card">
          <div class="card-title">Panel 2 &mdash; Drive Temperatures</div>
          <div class="form-group">
            <div class="form-row">
              <label for="enable-smart">Enable SMART Fallback Polling</label>
              <label class="toggle-switch">
                <input type="checkbox" id="enable-smart">
                <span class="slider"></span>
              </label>
            </div>
            <p class="hint">Runs <code>smartctl -n standby</code> on active array drives when Unraid reports <code>*</code>. Skips sleeping disks. The disk devices must be passed through to the container, see README.</p>
          </div>
          <div class="form-group">
            <div class="form-row">
              <label for="disk-refresh">Disk Refresh Interval</label>
              <span id="disk-refresh-val" style="color:var(--cyan); font-weight:700;">10s</span>
            </div>
            <input type="range" id="disk-refresh" min="5" max="300" step="5" value="10" oninput="document.getElementById('disk-refresh-val').textContent = this.value + 's'">
            <p class="hint">Seconds between reading Unraid <code>disks.ini</code> for temperatures, capacity and standby state.</p>
          </div>
        </div>

        <!-- Panel 3 Card -->
        <div class="card">
          <div class="card-title">Panel 3 &mdash; Storage Capacities</div>
          <p class="hint">Compact pill abbreviations prevent text from overflowing the fixed LCD HDD slots:</p>
          <table class="abbrev-table">
            <thead>
              <tr><th>Condition</th><th>Format</th><th>Example</th></tr>
            </thead>
            <tbody>
              <tr><td>Parity drive</td><td><code>P:&lt;size&gt;</code></td><td><code>P:15T</code></td></tr>
              <tr><td>Additional drive of a pool</td><td><code>+SSD&lt;first drive&gt;</code></td><td><code>+SSD1</code></td></tr>
              <tr><td>&ge; 10 TB used</td><td>Drop decimal</td><td><code>11T/15T</code></td></tr>
              <tr><td>1&ndash;9.9 TB used</td><td>1 decimal</td><td><code>7.5T/15T</code></td></tr>
              <tr><td>&lt; 1 TB used on TB drive</td><td>GB / TB</td><td><code>71G/4T</code></td></tr>
              <tr><td>GB-sized drive</td><td>GB / GB</td><td><code>420G/500G</code></td></tr>
            </tbody>
          </table>
        </div>
      </div>

      <div class="grid" style="margin-top:24px;">
        <!-- Panel 4 Card -->
        <div class="card">
          <div class="card-title" style="justify-content:space-between;">
            <span>Panel 4 &mdash; Docker Watchlist</span>
            <span class="active-iface-tag" id="docker-pin-count">0 / 8 pinned</span>
          </div>
          <p class="hint">Pin up to 8 containers. &le; 4 shows 1 full card each (name + uptime/downtime). 5&ndash;8 auto-flips between 2 sub-pages every half rotation interval.</p>
          <div id="docker-watchlist" class="watchlist-empty">Waiting for Docker socket (mount <code>/var/run/docker.sock:ro</code>)...</div>
        </div>

        <!-- Panel 5 Card -->
        <div class="card">
          <div class="card-title" style="justify-content:space-between;">
            <span>Panel 5 &mdash; VM Watchlist</span>
            <span class="active-iface-tag" id="vm-pin-count">0 / 8 pinned</span>
          </div>
          <p class="hint">Pin up to 8 VMs. &le; 4 shows 1 full card each (name + state / vCPU / RAM). 5&ndash;8 auto-flips between 2 sub-pages every half rotation interval.</p>
          <div id="vm-watchlist" class="watchlist-empty">Waiting for libvirt VM dirs (mount <code>/etc/libvirt/qemu:ro</code> and <code>/var/run/libvirt/qemu:ro</code>)...</div>
        </div>
      </div>

      <!-- Save Bar -->
      <div class="save-bar saved" id="save-bar">
        <div>
          <strong id="save-state">Loading settings...</strong>
          <span class="hint" style="margin-left:8px;">Changes take effect live in &lt; 5s without restarting.</span>
        </div>
        <div style="display:flex; align-items:center; gap:16px;">
          <span class="toast" id="save-toast">Settings saved & applied live!</span>
          <button type="submit" class="btn-primary" id="save-button" disabled>Save Settings</button>
        </div>
      </div>
    </form>

    <footer>
      <span>aoostar-display <span id="app-version"></span></span>
      <a href="https://github.com/cmdwedge/aoostar-display/blob/main/CHANGELOG.md" target="_blank" rel="noopener noreferrer">What's new</a>
      <a id="report-link" href="https://github.com/cmdwedge/aoostar-display/issues/new?template=bug_report.yml" target="_blank" rel="noopener noreferrer">Report a problem</a>
    </footer>
  </div>

  <script>
    document.getElementById('theme-select').value = theme;

    let currentSettings = {};
    let knownInterfaces = new Set(['br0', 'bond0', 'eth0', 'eth1']);
    let settingsLoaded = false;
    // Form content as of the last load or save, for detecting unsaved changes
    let savedState = null;
    let lastDockerListKey = null;
    let lastVmListKey = null;
    let pinnedContainers = [];
    let pinnedVms = [];

    function pad2(n) { return String(n).padStart(2, '0'); }

    function populateTimePicker(prefix, hhmm24, is12h) {
      const hSel = document.getElementById(prefix + '-h');
      const mSel = document.getElementById(prefix + '-m');
      const apSel = document.getElementById(prefix + '-ampm');

      const parts = (hhmm24 || '00:00').split(':');
      const h24 = parseInt(parts[0], 10) || 0;
      const m = parseInt(parts[1], 10) || 0;

      hSel.innerHTML = '';
      if (is12h) {
        for (let h = 1; h <= 12; h++) {
          const opt = document.createElement('option');
          opt.value = h;
          opt.textContent = pad2(h);
          hSel.appendChild(opt);
        }
        apSel.style.display = 'block';
        const isPm = h24 >= 12;
        const h12 = h24 % 12 === 0 ? 12 : h24 % 12;
        hSel.value = h12;
        apSel.value = isPm ? 'PM' : 'AM';
      } else {
        for (let h = 0; h < 24; h++) {
          const opt = document.createElement('option');
          opt.value = h;
          opt.textContent = pad2(h);
          hSel.appendChild(opt);
        }
        apSel.style.display = 'none';
        hSel.value = h24;
      }

      mSel.innerHTML = '';
      for (let mm = 0; mm < 60; mm++) {
        const opt = document.createElement('option');
        opt.value = mm;
        opt.textContent = pad2(mm);
        mSel.appendChild(opt);
      }
      mSel.value = m;
    }

    function readTimePicker24(prefix, is12h) {
      let h = parseInt(document.getElementById(prefix + '-h').value, 10) || 0;
      const m = parseInt(document.getElementById(prefix + '-m').value, 10) || 0;
      if (is12h) {
        const ampm = document.getElementById(prefix + '-ampm').value;
        if (ampm === 'PM' && h < 12) h += 12;
        if (ampm === 'AM' && h === 12) h = 0;
      }
      return pad2(h) + ':' + pad2(m);
    }

    let pickerIs12h = false;
    function onTimeFormatChanged() {
      const start24 = readTimePicker24('sleep-start', pickerIs12h);
      const end24 = readTimePicker24('sleep-end', pickerIs12h);
      pickerIs12h = document.getElementById('time-format').value === '12h';
      populateTimePicker('sleep-start', start24, pickerIs12h);
      populateTimePicker('sleep-end', end24, pickerIs12h);
      document.getElementById('sleep-format-hint').textContent = pickerIs12h
        ? 'Turn off LCD backlight during overnight hours (12-hour).'
        : 'Turn off LCD backlight during overnight hours (24-hour).';
    }

    function renderWatchlist(containerId, countId, allNames, pinnedArr, onChange, emptyMsg) {
      const box = document.getElementById(containerId);
      const countEl = document.getElementById(countId);
      countEl.textContent = pinnedArr.length + ' / 8 pinned';

      // Also list pinned names which no longer exist, otherwise they couldn't be unpinned
      const isKnown = (name) => allNames.some((n) => n.toLowerCase() === name.toLowerCase());
      const missing = pinnedArr.filter((name) => !isKnown(name));
      const names = missing.concat(allNames);

      if (names.length === 0) {
        box.className = 'watchlist-empty';
        box.textContent = emptyMsg;
        return;
      }

      box.className = 'watchlist-box';
      box.innerHTML = '';
      names.forEach((name) => {
        const label = document.createElement('label');
        label.className = 'watchlist-item';
        const cb = document.createElement('input');
        cb.type = 'checkbox';
        cb.value = name;
        cb.checked = pinnedArr.includes(name);
        cb.onchange = () => {
          if (cb.checked) {
            if (pinnedArr.length >= 8) {
              cb.checked = false;
              return;
            }
            if (!pinnedArr.includes(name)) pinnedArr.push(name);
          } else {
            const idx = pinnedArr.indexOf(name);
            if (idx !== -1) pinnedArr.splice(idx, 1);
          }
          countEl.textContent = pinnedArr.length + ' / 8 pinned';
          if (onChange) onChange();
        };
        const span = document.createElement('span');
        span.textContent = missing.includes(name) ? name + ' (missing)' : name;
        span.title = name;
        label.appendChild(cb);
        label.appendChild(span);
        box.appendChild(label);
      });
    }

    function syncInterfaceDropdown(sensors) {
      const select = document.getElementById('net-iface-select');
      const prevValue = select.value || (currentSettings.network && currentSettings.network.interface !== 'auto' ? currentSettings.network.interface : '');

      if (sensors) {
        Object.keys(sensors).forEach((key) => {
          const m = key.match(/^network_(.+)_total_received_bytes$/);
          if (m && m[1]) {
            knownInterfaces.add(m[1]);
          }
        });
      }
      if (prevValue && prevValue !== 'auto') {
        knownInterfaces.add(prevValue);
      }

      const priority = ['br0', 'bond0', 'eth0', 'eth1'];
      const sorted = Array.from(knownInterfaces).sort((a, b) => {
        const ia = priority.indexOf(a);
        const ib = priority.indexOf(b);
        if (ia !== -1 && ib !== -1) return ia - ib;
        if (ia !== -1) return -1;
        if (ib !== -1) return 1;
        return a.localeCompare(b);
      });

      select.innerHTML = '';
      sorted.forEach((iface) => {
        const opt = document.createElement('option');
        opt.value = iface;
        const ip = sensors && sensors['network_' + iface + '_address0'];
        opt.textContent = ip ? iface + ' (' + ip + ')' : iface;
        select.appendChild(opt);
      });

      if (prevValue && prevValue !== 'auto' && sorted.includes(prevValue)) {
        select.value = prevValue;
      } else if (sensors && sensors.net_interface && sorted.includes(sensors.net_interface)) {
        select.value = sensors.net_interface;
      }
    }

    async function loadStatus() {
      try {
        const res = await fetch('/api/status');
        if (!res.ok) return;
        const data = await res.json();

        if (data.version && document.getElementById('app-version').textContent !== data.version) {
          document.getElementById('app-version').textContent = data.version;
          document.getElementById('report-link').href =
            'https://github.com/cmdwedge/aoostar-display/issues/new?template=bug_report.yml&version=' + encodeURIComponent(data.version);
        }

        const badge = document.getElementById('status-badge');
        const bezel = document.getElementById('lcd-bezel');
        const headerText = document.getElementById('header-status');
        const modeLabel = (data.power_state || 'auto').toUpperCase();
        if (!data.display_connected) {
          // the preview is still updated
          badge.classList.add('sleeping');
          bezel.classList.remove('sleeping');
          headerText.textContent = 'Display Not Connected';
        } else if (data.is_sleeping) {
          badge.classList.add('sleeping');
          bezel.classList.add('sleeping');
          headerText.textContent = 'Backlight Off (' + modeLabel + ')';
        } else {
          badge.classList.remove('sleeping');
          bezel.classList.remove('sleeping');
          const pName = data.active_panel_name ? ' • ' + data.active_panel_name.split(' ')[0] + ' ' + (data.active_panel_name.split(' ')[1] || '') : '';
          headerText.textContent = 'Active (' + modeLabel + ')' + pName.trimEnd();
        }

        if (data.sensors) {
          const s = data.sensors;
          const rawCpu = s.cpu_usage_percent ?? s.cpu_percent;
          const cpuParsed = rawCpu !== undefined ? parseFloat(rawCpu) : NaN;
          document.getElementById('stat-ip').textContent = s.net_ip_address || s.net_default_ip_address || '--';
          document.getElementById('stat-cpu-temp').textContent = s.cpu_temperature ? s.cpu_temperature + '°' : '--';
          document.getElementById('stat-cpu-load').textContent = !isNaN(cpuParsed) ? Math.round(cpuParsed) + '%' : '--';
          document.getElementById('stat-ram').textContent = s.memory_Temperature || '--';
          document.getElementById('stat-up').textContent = s.net_upload_speed || '--';
          document.getElementById('stat-down').textContent = s.net_download_speed || '--';
          document.getElementById('stat-array').textContent = s.unraid_array_summary || '--';
          if (s.net_interface) {
            document.getElementById('auto-iface-badge').textContent = 'Active: ' + s.net_interface;
          }
          syncInterfaceDropdown(s);
          
          if (s.unraid_all_disks_standby === 'true') {
            document.getElementById('stat-standby').textContent = 'All Standby';
            document.getElementById('stat-standby').style.color = 'var(--orange)';
          } else {
            const active = s.unraid_active_disks || '?';
            const total = s.unraid_total_disks || '?';
            document.getElementById('stat-standby').textContent = active + '/' + total + ' Active';
            document.getElementById('stat-standby').style.color = 'var(--cyan)';
          }

          const dockerEl = document.getElementById('stat-docker');
          dockerEl.textContent = s.docker_summary || 'N/A';
          const dockerProbs = parseInt(s.docker_problems || '0', 10);
          dockerEl.style.color = dockerProbs > 0 ? 'var(--red)' : 'var(--cyan)';

          document.getElementById('stat-vms').textContent = s.vm_summary || 'N/A';

          const dockerListRaw = s.docker_all_containers || '';
          const dockerKey = (s.docker_available || '') + ':' + dockerListRaw + ':' + pinnedContainers.join('|');
          if (dockerKey !== lastDockerListKey) {
            lastDockerListKey = dockerKey;
            const list = dockerListRaw ? dockerListRaw.split('|').filter(Boolean) : [];
            renderWatchlist(
              'docker-watchlist',
              'docker-pin-count',
              list,
              pinnedContainers,
              null,
              s.docker_available === 'true'
                ? 'No Docker containers found.'
                : 'Docker socket not mounted. Add -v /var/run/docker.sock:/var/run/docker.sock:ro to enable Panel 4.'
            );
          }

          const vmListRaw = s.vm_all_vms || '';
          const vmKey = (s.vm_available || '') + ':' + vmListRaw + ':' + pinnedVms.join('|');
          if (vmKey !== lastVmListKey) {
            lastVmListKey = vmKey;
            const list = vmListRaw ? vmListRaw.split('|').filter(Boolean) : [];
            renderWatchlist(
              'vm-watchlist',
              'vm-pin-count',
              list,
              pinnedVms,
              null,
              s.vm_available === 'true'
                ? 'No virtual machines configured.'
                : 'Libvirt dirs not mounted. Add -v /etc/libvirt/qemu:/etc/libvirt/qemu:ro -v /var/run/libvirt/qemu:/var/run/libvirt/qemu:ro to enable Panel 5.'
            );
          }
        }
      } catch (e) {
        console.error("Status load failed", e);
      }
    }

    async function loadSettings() {
      try {
        const res = await fetch('/api/settings');
        if (!res.ok) throw new Error(await res.text());
        currentSettings = await res.json();
        
        // Populate form
        const g = currentSettings.general || {};
        const p = currentSettings.power || {};
        const n = currentSettings.network || {};

        document.getElementById('switch-time').value = g.switchTime || 30;
        document.getElementById('switch-time-val').textContent = (g.switchTime || 30) + 's';
        document.getElementById('temp-unit').value = g.tempUnit || 'C';
        document.getElementById('date-format').value = g.dateFormat || 'DD/MM';
        document.getElementById('time-format').value = g.timeFormat || '24h';
        pickerIs12h = (g.timeFormat || '24h') === '12h';
        document.getElementById('sleep-format-hint').textContent = pickerIs12h
          ? 'Turn off LCD backlight during overnight hours (12-hour).'
          : 'Turn off LCD backlight during overnight hours (24-hour).';

        const savedIface = (n.interface || 'auto').trim();
        if (!savedIface || savedIface === 'auto') {
          document.getElementById('net-mode-auto').checked = true;
        } else {
          knownInterfaces.add(savedIface);
          syncInterfaceDropdown(null);
          document.getElementById('net-mode-pin').checked = true;
          document.getElementById('net-iface-select').value = savedIface;
        }

        const activePanels = g.activePanels || [1, 2, 3, 4];
        document.getElementById('panel-1').checked = activePanels.includes(1);
        document.getElementById('panel-2').checked = activePanels.includes(2);
        document.getElementById('panel-3').checked = activePanels.includes(3);
        document.getElementById('panel-4').checked = activePanels.includes(4);
        document.getElementById('panel-5').checked = activePanels.includes(5);

        pinnedContainers = Array.isArray(currentSettings.docker?.pinnedContainers)
          ? currentSettings.docker.pinnedContainers.slice(0, 8)
          : [];
        pinnedVms = Array.isArray(currentSettings.vms?.pinnedVms)
          ? currentSettings.vms.pinnedVms.slice(0, 8)
          : [];
        lastDockerListKey = null;
        lastVmListKey = null;
        document.getElementById('docker-pin-count').textContent = pinnedContainers.length + ' / 8 pinned';
        document.getElementById('vm-pin-count').textContent = pinnedVms.length + ' / 8 pinned';

        const sObj = currentSettings.sensors || {};
        document.getElementById('enable-smart').checked = !!sObj.enableSmart;
        document.getElementById('disk-refresh').value = sObj.diskRefreshSeconds || 10;
        document.getElementById('disk-refresh-val').textContent = (sObj.diskRefreshSeconds || 10) + 's';

        document.getElementById('sleep-schedule').checked = !!p.sleepScheduleEnabled;
        populateTimePicker('sleep-start', p.sleepStartTime || '23:00', pickerIs12h);
        populateTimePicker('sleep-end', p.sleepEndTime || '07:00', pickerIs12h);

        document.getElementById('sleep-standby').checked = !!p.sleepOnAllDisksStandby;
        document.getElementById('standby-delay').value = p.standbyDelaySeconds || 300;
        document.getElementById('standby-delay-val').textContent = ((p.standbyDelaySeconds || 300) / 60) + ' min';

        document.getElementById('wake-disk').checked = p.wakeOnDiskActivity !== false;
        document.getElementById('wake-net').checked = !!p.wakeOnNetworkActivity;
        const wakeMb = Math.max(1, Math.round((p.networkWakeThresholdBytes || 5242880) / 1048576));
        document.getElementById('net-wake-mb').value = wakeMb;
        document.getElementById('net-wake-mb-val').textContent = wakeMb + ' MB/s';
        settingsLoaded = true;
        savedState = JSON.stringify(readForm());
        updateSaveBar();
      } catch (e) {
        console.error("Settings load failed", e);
        setTimeout(loadSettings, 3000);
      }
    }

    // Returns the settings document for the current content of the form
    function readForm() {
      const activePanels = [];
      if (document.getElementById('panel-1').checked) activePanels.push(1);
      if (document.getElementById('panel-2').checked) activePanels.push(2);
      if (document.getElementById('panel-3').checked) activePanels.push(3);
      if (document.getElementById('panel-4').checked) activePanels.push(4);
      if (document.getElementById('panel-5').checked) activePanels.push(5);
      if (activePanels.length === 0) activePanels.push(1);

      return {
        general: {
          webPort: currentSettings.general?.webPort || 8744,
          switchTime: parseInt(document.getElementById('switch-time').value, 10),
          refreshInterval: currentSettings.general?.refreshInterval || 1,
          tempUnit: document.getElementById('temp-unit').value,
          dateFormat: document.getElementById('date-format').value,
          timeFormat: document.getElementById('time-format').value,
          activePanels: activePanels
        },
        network: {
          interface: document.getElementById('net-mode-auto').checked
            ? 'auto'
            : (document.getElementById('net-iface-select').value || 'auto')
        },
        power: {
          sleepScheduleEnabled: document.getElementById('sleep-schedule').checked,
          sleepStartTime: readTimePicker24('sleep-start', pickerIs12h),
          sleepEndTime: readTimePicker24('sleep-end', pickerIs12h),
          sleepOnAllDisksStandby: document.getElementById('sleep-standby').checked,
          standbyDelaySeconds: parseInt(document.getElementById('standby-delay').value, 10),
          wakeOnDiskActivity: document.getElementById('wake-disk').checked,
          wakeOnNetworkActivity: document.getElementById('wake-net').checked,
          networkWakeThresholdBytes: parseInt(document.getElementById('net-wake-mb').value, 10) * 1048576
        },
        sensors: {
          sensorRefreshSeconds: currentSettings.sensors?.sensorRefreshSeconds || 2,
          diskRefreshSeconds: parseInt(document.getElementById('disk-refresh').value, 10),
          enableSmart: document.getElementById('enable-smart').checked
        },
        docker: {
          pinnedContainers: pinnedContainers.slice(0, 8)
        },
        vms: {
          pinnedVms: pinnedVms.slice(0, 8)
        }
      };
    }

    function hasUnsavedChanges() {
      return settingsLoaded && JSON.stringify(readForm()) !== savedState;
    }

    function updateSaveBar() {
      if (!settingsLoaded) return;
      const unsaved = hasUnsavedChanges();
      document.getElementById('save-bar').classList.toggle('saved', !unsaved);
      document.getElementById('save-state').textContent = unsaved ? 'You have unsaved changes' : 'No unsaved changes';
      document.getElementById('save-button').disabled = !unsaved;
      if (unsaved) document.getElementById('save-toast').style.display = 'none';
    }

    async function saveSettings(e) {
      e.preventDefault();
      if (!settingsLoaded) {
        // The form still contains default values, which would overwrite the stored settings
        alert('The current settings have not been loaded yet. Please try again in a few seconds.');
        return;
      }
      const payload = readForm();

      try {
        const res = await fetch('/api/settings', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify(payload)
        });
        if (!res.ok) throw new Error(await res.text());
        // Not the current form: it might have been changed again in the meantime
        savedState = JSON.stringify(payload);
        updateSaveBar();
        const toast = document.getElementById('save-toast');
        toast.style.display = 'inline';
        setTimeout(() => { toast.style.display = 'none'; }, 4000);
      } catch (err) {
        alert('Failed to save settings: ' + err.message);
      }
    }

    async function setPower(action) {
      try {
        await fetch('/api/power', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ action: action })
        });
        setTimeout(refreshPreview, 1000);
      } catch (e) {
        console.error("Power action failed", e);
      }
    }

    async function nextPanel() {
      try {
        await fetch('/api/panel/switch', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ action: 'next' })
        });
        setTimeout(refreshPreview, 1200);
      } catch (e) {
        console.error("Next panel failed", e);
      }
    }

    function refreshPreview() {
      const img = document.getElementById('lcd-preview');
      img.src = '/api/preview?t=' + new Date().getTime();
    }

    // These events are received after the handlers of the individual controls
    const settingsForm = document.getElementById('settings-form');
    settingsForm.addEventListener('input', updateSaveBar);
    settingsForm.addEventListener('change', updateSaveBar);
    window.addEventListener('beforeunload', (e) => {
      if (hasUnsavedChanges()) {
        e.preventDefault();
        e.returnValue = '';
      }
    });

    setInterval(refreshPreview, 2000);
    setInterval(loadStatus, 3000);

    loadSettings();
    loadStatus();
  </script>
</body>
</html>
"#;
