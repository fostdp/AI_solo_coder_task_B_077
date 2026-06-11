window.EolPlanner = (function() {
  var API_BASE = 'http://localhost:8080';

  function init() {}

  function getEolReport(satId) {
    return fetch(API_BASE + '/api/satellites/' + satId + '/eol-report')
      .then(function(r) {
        if (!r.ok) throw new Error('HTTP ' + r.status);
        return r.json();
      });
  }

  function getEolReportWithStorm(satId) {
    return fetch(API_BASE + '/api/satellites/' + satId + '/eol-report-storm')
      .then(function(r) {
        if (!r.ok) throw new Error('HTTP ' + r.status);
        return r.json();
      });
  }

  function getDeorbitPlan(satId) {
    return fetch(API_BASE + '/api/satellites/' + satId + '/deorbit-plan')
      .then(function(r) {
        if (!r.ok) throw new Error('HTTP ' + r.status);
        return r.json();
      });
  }

  function getGroundTrack(satId) {
    return fetch(API_BASE + '/api/satellites/' + satId + '/ground-track')
      .then(function(r) {
        if (!r.ok) throw new Error('HTTP ' + r.status);
        return r.json();
      });
  }

  function getDisposalStatusColor(status) {
    var colorMap = {
      'nominal': '#4ecdc4',
      'monitoring': '#ffd700',
      'controlled_deorbit_required': '#ff8800',
      'uncontrolled_reentry_risk': '#ff4444',
      'unknown': '#6888b8'
    };
    return colorMap[status] || '#6888b8';
  }

  function renderEolReport(container, report) {
    if (!container || !report) return;

    var statusColor = getDisposalStatusColor(report.disposal_status);
    var reentryDate = report.predicted_reentry_date
      ? new Date(report.predicted_reentry_date).toLocaleDateString()
      : '--';

    var html = '<div class="eol-section">' +
      '<h5>处置状态: <span style="color:' + statusColor + '">' + report.disposal_status + '</span></h5>' +
      '<table>' +
        '<tr><td>距再入天数</td><td>' + (report.days_to_reentry < 99999 ? report.days_to_reentry.toFixed(0) + ' \u5929' : '> 100\u5E74') + '</td></tr>' +
        '<tr><td>预测再入日期</td><td>' + reentryDate + '</td></tr>' +
        '<tr><td>轨道衰减率</td><td>' + report.orbit_decay_rate_km_day.toFixed(4) + ' km/\u5929</td></tr>' +
        '<tr><td>落区纬度</td><td>' + report.predicted_landing_latitude.toFixed(2) + '\u00B0</td></tr>' +
        '<tr><td>落区经度</td><td>' + report.predicted_landing_longitude.toFixed(2) + '\u00B0</td></tr>' +
        '<tr><td>落区不确定性</td><td>' + report.landing_uncertainty_km.toFixed(0) + ' km</td></tr>' +
        '<tr><td>离轨\u0394V</td><td>' + report.deorbit_dv_required.toFixed(2) + ' m/s</td></tr>' +
        '<tr><td>离轨燃料</td><td>' + report.deorbit_fuel_required.toFixed(2) + ' kg</td></tr>' +
        '<tr><td>离轨可行</td><td style="color:' + (report.deorbit_feasible ? '#4ecdc4' : '#ff4444') + '">' + (report.deorbit_feasible ? '\u662F' : '\u5426') + '</td></tr>' +
      '</table>' +
    '</div>';

    container.innerHTML = html;
  }

  function renderGroundTrack(container, data) {
    if (!container) return;
    if (!data || !Array.isArray(data) || data.length === 0) {
      container.innerHTML = '<div style="color:#6888b8;font-size:11px;padding:4px">\u6682\u65E0\u5730\u9762\u8F68\u8FF9\u6570\u636E</div>';
      return;
    }

    var html = '<h5 style="font-size:10px;color:#6888b8;margin:6px 0 4px">\u5730\u9762\u8F68\u8FF9</h5>' +
      '<table class="telemetry-table">' +
      '<thead><tr><th>\u65F6\u95F4\u504F\u79FB(\u5929)</th><th>\u7EAC\u5EA6(\u00B0)</th><th>\u7ECF\u5EA6(\u00B0)</th><th>\u9AD8\u5EA6(km)</th></tr></thead><tbody>';

    data.forEach(function(p) {
      html += '<tr>' +
        '<td>' + (p.time_offset_days != null ? p.time_offset_days.toFixed(2) : '--') + '</td>' +
        '<td>' + (p.latitude != null ? p.latitude.toFixed(4) : '--') + '</td>' +
        '<td>' + (p.longitude != null ? p.longitude.toFixed(4) : '--') + '</td>' +
        '<td>' + (p.altitude_km != null ? p.altitude_km.toFixed(2) : '--') + '</td>' +
      '</tr>';
    });

    html += '</tbody></table>';
    container.innerHTML = html;
  }

  function renderDeorbitSteps(container, plan) {
    if (!container || !plan || !plan.steps || plan.steps.length === 0) return;

    var html = '<div class="deorbit-steps"><h5 style="font-size:10px;color:#6888b8;margin:6px 0 4px">\u79BB\u8F68\u673A\u52A8\u5E8F\u5217</h5>';
    plan.steps.forEach(function(step) {
      html += '<div class="deorbit-step">' +
        '<span class="step-num">Step ' + step.step_number + '</span> ' +
        step.description +
        (step.delta_v_m_s > 0 ? ' | \u0394V=' + step.delta_v_m_s.toFixed(2) + ' m/s' : '') +
        (step.fuel_cost_kg > 0 ? ' | Fuel=' + step.fuel_cost_kg.toFixed(2) + ' kg' : '') +
        (step.wait_days > 0 ? ' | Wait=' + step.wait_days.toFixed(0) + 'd' : '') +
      '</div>';
    });
    html += '</div>';
    container.innerHTML += html;
  }

  return {
    init: init,
    getEolReport: getEolReport,
    getEolReportWithStorm: getEolReportWithStorm,
    getDeorbitPlan: getDeorbitPlan,
    getGroundTrack: getGroundTrack,
    getDisposalStatusColor: getDisposalStatusColor,
    renderEolReport: renderEolReport,
    renderGroundTrack: renderGroundTrack,
    renderDeorbitSteps: renderDeorbitSteps
  };
})();
