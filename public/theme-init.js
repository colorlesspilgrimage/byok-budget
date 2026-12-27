/* Pre-hydration appearance bootstrap: prevents flash of light theme or default accent. CSP-safe (external script). */
(function () {
  var PRESETS = {"teal": ["#f0fdfa", "#ccfbf1", "#99f6e4", "#5eead4", "#2dd4bf", "#14b8a6", "#0d9488", "#0f766e", "#115e59", "#134e4a", "#042f2e"], "cyan": ["#ecfeff", "#cffafe", "#a5f3fc", "#67e8f9", "#22d3ee", "#06b6d4", "#0891b2", "#0e7490", "#155e75", "#164e63", "#083344"], "blue": ["#eff6ff", "#dbeafe", "#bfdbfe", "#93c5fd", "#60a5fa", "#3b82f6", "#2563eb", "#1d4ed8", "#1e40af", "#1e3a8a", "#172554"], "indigo": ["#eef2ff", "#e0e7ff", "#c7d2fe", "#a5b4fc", "#818cf8", "#6366f1", "#4f46e5", "#4338ca", "#3730a3", "#312e81", "#1e1b4b"], "violet": ["#f5f3ff", "#ede9fe", "#ddd6fe", "#c4b5fd", "#a78bfa", "#8b5cf6", "#7c3aed", "#6d28d9", "#5b21b6", "#4c1d95", "#2e1065"], "fuchsia": ["#fdf4ff", "#fae8ff", "#f5d0fe", "#f0abfc", "#e879f9", "#d946ef", "#c026d3", "#a21caf", "#86198f", "#701a75", "#4a044e"], "rose": ["#fff1f2", "#ffe4e6", "#fecdd3", "#fda4af", "#fb7185", "#f43f5e", "#e11d48", "#be123c", "#9f1239", "#881337", "#4c0519"], "orange": ["#fff7ed", "#ffedd5", "#fed7aa", "#fdba74", "#fb923c", "#f97316", "#ea580c", "#c2410c", "#9a3412", "#7c2d12", "#431407"], "amber": ["#fffbeb", "#fef3c7", "#fde68a", "#fcd34d", "#fbbf24", "#f59e0b", "#d97706", "#b45309", "#92400e", "#78350f", "#451a03"], "emerald": ["#ecfdf5", "#d1fae5", "#a7f3d0", "#6ee7b7", "#34d399", "#10b981", "#059669", "#047857", "#065f46", "#064e3b", "#022c22"]};
  var LIGHTNESS = { 50: 0.975, 100: 0.945, 200: 0.88, 300: 0.79, 400: 0.66, 500: 0.54, 600: 0.46, 700: 0.38, 800: 0.3, 900: 0.24, 950: 0.15 };
  function clamp01(n) { return Math.min(1, Math.max(0, n)); }
  function toHex(h, s, l) {
    var hue = ((h % 360) + 360) % 360;
    var c = (1 - Math.abs(2 * l - 1)) * s;
    var x = c * (1 - Math.abs(((hue / 60) % 2) - 1));
    var m = l - c / 2, r = 0, g = 0, b = 0;
    if (hue < 60) { r = c; g = x; } else if (hue < 120) { r = x; g = c; }
    else if (hue < 180) { g = c; b = x; } else if (hue < 240) { g = x; b = c; }
    else if (hue < 300) { r = x; b = c; } else { r = c; b = x; }
    return [r, g, b].map(function (v) { return Math.round((v + m) * 255).toString(16).padStart(2, '0'); }).join('');
  }
  function customScale(hex) {
    var r = parseInt(hex.slice(1, 3), 16) / 255, g = parseInt(hex.slice(3, 5), 16) / 255, b = parseInt(hex.slice(5, 7), 16) / 255;
    var max = Math.max(r, g, b), min = Math.min(r, g, b), l = (max + min) / 2, s = 0, h = 0;
    if (max !== min) {
      var d = max - min;
      s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
      if (max === r) h = (g - b) / d + (g < b ? 6 : 0); else if (max === g) h = (b - r) / d + 2; else h = (r - g) / d + 4;
      h *= 60;
    }
    var out = {};
    Object.keys(LIGHTNESS).forEach(function (k) {
      var shade = Number(k), sf = shade <= 200 ? 0.8 : shade >= 800 ? 0.92 : 1;
      out[k] = '#' + toHex(h, Math.min(0.96, s * sf), LIGHTNESS[k]);
    });
    return out;
  }
  try {
    var root = document.documentElement;
    var dark = localStorage.getItem('byok-theme') === 'dark';
    root.classList.toggle('dark', dark);
    root.style.colorScheme = dark ? 'dark' : 'light';
    var pref = { presetId: 'teal' };
    var raw = localStorage.getItem('byok-accent');
    if (raw) { try { pref = JSON.parse(raw) || pref; } catch (e2) { pref = { presetId: 'teal' }; } }
    var scale = null;
    if (pref.presetId === 'custom' && typeof pref.customHex === 'string' && /^#[0-9a-fA-F]{6}$/.test(pref.customHex)) {
      scale = customScale(pref.customHex);
    } else {
      scale = PRESETS[pref.presetId] || PRESETS.teal;
      if (Array.isArray(scale)) {
        var arr = scale, obj = {}, shades = [50, 100, 200, 300, 400, 500, 600, 700, 800, 900, 950];
        for (var i = 0; i < shades.length; i++) obj[shades[i]] = arr[i];
        scale = obj;
      }
    }
    Object.keys(scale).forEach(function (k) { root.style.setProperty('--accent-' + k, scale[k]); });
    root.dataset.accent = pref.presetId || 'teal';
  } catch (e) {}
})();
