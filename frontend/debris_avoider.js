window.DebrisAvoider = (function() {
  var API_BASE = 'http://localhost:8080';

  function init() {}

  function getHighRiskDebris(horizonHours, probabilityThreshold) {
    return fetch(API_BASE + '/api/debris/high-risk')
      .then(function(r) {
        if (!r.ok) throw new Error('HTTP ' + r.status);
        return r.json();
      });
  }

  function getDebrisList() {
    return fetch(API_BASE + '/api/debris')
      .then(function(r) {
        if (!r.ok) throw new Error('HTTP ' + r.status);
        return r.json();
      });
  }

  function getDebrisPositions() {
    return fetch(API_BASE + '/api/debris/positions')
      .then(function(r) {
        if (!r.ok) throw new Error('HTTP ' + r.status);
        return r.json();
      });
  }

  function getDebrisOrbitPath(debrisId) {
    return fetch(API_BASE + '/api/debris/' + debrisId + '/orbit-path')
      .then(function(r) {
        if (!r.ok) throw new Error('HTTP ' + r.status);
        return r.json();
      });
  }

  function renderDebrisAlertBadge(alert) {
    if (alert.satellite_name_2 && alert.satellite_name_2.indexOf('DEBRIS-') === 0) {
      return '<span class="alert-badge debris-badge">\u26A0 DEBRIS</span>';
    }
    return '';
  }

  function formatDebrisName(satelliteId, satelliteName) {
    if (satelliteId >= 0x8000) {
      return 'DEBRIS-' + String(satelliteId & 0x7FFF).padStart(5, '0');
    }
    return satelliteName || 'SAT-' + String(satelliteId).padStart(3, '0');
  }

  return {
    init: init,
    getHighRiskDebris: getHighRiskDebris,
    getDebrisList: getDebrisList,
    getDebrisPositions: getDebrisPositions,
    getDebrisOrbitPath: getDebrisOrbitPath,
    renderDebrisAlertBadge: renderDebrisAlertBadge,
    formatDebrisName: formatDebrisName
  };
})();
