window.SpaceWeatherResponder = (function() {
  var API_BASE = 'http://localhost:8080';
  var preAlertActive = false;

  function init() {}

  function getStatus() {
    return fetch(API_BASE + '/api/solar-storm/status')
      .then(function(r) {
        if (!r.ok) throw new Error('HTTP ' + r.status);
        return r.json();
      });
  }

  function getHistory() {
    return fetch(API_BASE + '/api/solar-storm/history')
      .then(function(r) {
        if (!r.ok) throw new Error('HTTP ' + r.status);
        return r.json();
      });
  }

  function getAttitudeCommands() {
    return fetch(API_BASE + '/api/solar-storm/attitude-commands')
      .then(function(r) {
        if (!r.ok) throw new Error('HTTP ' + r.status);
        return r.json();
      });
  }

  function getStormClassColor(stormClass) {
    var colorMap = {
      'A': '#4ecdc4',
      'C': '#ffd700',
      'M': '#ff8800',
      'X': '#ff2200'
    };
    return colorMap[stormClass] || '#4ecdc4';
  }

  function updateStormBanner(stormStatus) {
    var banner = document.getElementById('storm-banner');
    var statStorm = document.getElementById('stat-storm');

    if (!stormStatus || !stormStatus.active_storm) {
      if (banner) banner.classList.remove('active');
      if (statStorm) {
        statStorm.textContent = '\u6B63\u5E38';
        statStorm.style.color = '#4ecdc4';
      }
      preAlertActive = false;
      return;
    }

    var storm = stormStatus.active_storm;
    if (banner) {
      banner.classList.add('active');
      var classBadge = document.getElementById('storm-class-badge');
      if (classBadge) {
        classBadge.textContent = storm.storm_class + '\u7EA7';
        classBadge.className = 'storm-class ' + storm.storm_class;
      }
      var kpEl = document.getElementById('storm-kp');
      if (kpEl) kpEl.textContent = storm.kp_index.toFixed(1);
      var countEl = document.getElementById('storm-affected-count');
      if (countEl) countEl.textContent = (stormStatus.affected_satellites || []).length;
      var dragEl = document.getElementById('storm-drag');
      if (dragEl) dragEl.textContent = storm.drag_multiplier.toFixed(1);
    }

    if (statStorm) {
      var color = storm.kp_index >= 9 ? '#ff2200' : storm.kp_index >= 7 ? '#ff8800' : '#ffd700';
      statStorm.textContent = storm.storm_class + '\u7EA7 Kp=' + storm.kp_index.toFixed(1);
      statStorm.style.color = color;
    }

    if (stormStatus.uncertainty_scale != null && banner) {
      var uncEl = document.getElementById('storm-uncertainty');
      if (uncEl) {
        uncEl.textContent = stormStatus.uncertainty_scale.toFixed(2);
      } else {
        var uncSpan = document.createElement('span');
        uncSpan.id = 'storm-uncertainty';
        uncSpan.style.cssText = 'margin-left:10px;font-size:11px;color:#ffcc00';
        uncSpan.textContent = '\u4E0D\u786E\u5B9A\u6027\u500D\u7387: ' + stormStatus.uncertainty_scale.toFixed(2);
        banner.appendChild(uncSpan);
      }
    }

    getAttitudeCommands()
      .then(function(data) {
        if (!data || !Array.isArray(data) || data.length === 0) return;
        if (!banner) return;
        var cmdDiv = document.getElementById('storm-attitude-commands');
        if (!cmdDiv) {
          cmdDiv = document.createElement('div');
          cmdDiv.id = 'storm-attitude-commands';
          cmdDiv.style.cssText = 'margin-top:6px;padding:4px 8px;background:rgba(255,136,0,0.15);border-radius:4px;font-size:11px';
          banner.appendChild(cmdDiv);
        }
        var html = '<span style="color:#ff8800">\u59FF\u6001\u6307\u4EE4:</span> ';
        data.forEach(function(cmd, i) {
          html += 'SAT-' + String(cmd.satellite_id).padStart(3, '0') + ': ' + cmd.command + ' (' + cmd.reason + ')' + (i < data.length - 1 ? ' | ' : '');
        });
        cmdDiv.innerHTML = html;
      })
      .catch(function() {});
  }

  function startAutoRefresh(intervalMs) {
    var interval = intervalMs || 60000;
    setInterval(function() {
      getStatus()
        .then(function(status) {
          updateStormBanner(status);
        })
        .catch(function() {});
    }, interval);
  }

  function isPreAlertActive() {
    return preAlertActive;
  }

  return {
    init: init,
    getStatus: getStatus,
    getHistory: getHistory,
    getAttitudeCommands: getAttitudeCommands,
    getStormClassColor: getStormClassColor,
    updateStormBanner: updateStormBanner,
    startAutoRefresh: startAutoRefresh,
    isPreAlertActive: isPreAlertActive
  };
})();
