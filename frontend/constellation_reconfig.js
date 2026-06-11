window.ConstellationReconfig = (function() {
  var API_BASE = 'http://localhost:8080';

  function init() {}

  function computeReconfig(failedSatelliteIds) {
    return fetch(API_BASE + '/api/constellation/reconfig', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ failed_satellite_ids: failedSatelliteIds })
    })
      .then(function(r) {
        if (!r.ok) throw new Error('HTTP ' + r.status);
        return r.json();
      });
  }

  function getReconfigPlans() {
    return fetch(API_BASE + '/api/constellation/reconfig-plans')
      .then(function(r) {
        if (!r.ok) throw new Error('HTTP ' + r.status);
        return r.json();
      });
  }

  function renderReconfigUI(container, satId) {
    if (!container) return;
    container.innerHTML =
      '<div style="font-size:11px;color:#8899bb;margin-bottom:6px">\u6807\u8BB0\u6B64\u536B\u661F\u4E3A\u5931\u6548\u5E76\u8BA1\u7B97\u661F\u5EA7\u91CD\u6784\u65B9\u6848</div>' +
      '<button class="reconfig-btn" id="reconfig-btn-' + satId + '" onclick="window.ConstellationReconfig.triggerCompute(' + satId + ')">\u8BA1\u7B97\u91CD\u6784\u65B9\u6848</button>' +
      '<div id="reconfig-result-' + satId + '"></div>';
  }

  function triggerCompute(satId) {
    var btn = document.getElementById('reconfig-btn-' + satId);
    if (btn) {
      btn.disabled = true;
      btn.textContent = '\u8BA1\u7B97\u4E2D...';
    }

    computeReconfig([satId])
      .then(function(plan) {
        renderReconfigResult(satId, plan);
        if (window.SatDetailView && typeof window.SatDetailView.showToast === 'function') {
          window.SatDetailView.showToast('\u661F\u5EA7\u91CD\u6784\u65B9\u6848\u8BA1\u7B97\u5B8C\u6210', 'success');
        }
      })
      .catch(function(err) {
        if (btn) {
          btn.disabled = false;
          btn.textContent = '\u8BA1\u7B97\u91CD\u6784\u65B9\u6848';
        }
        if (window.SatDetailView && typeof window.SatDetailView.showToast === 'function') {
          window.SatDetailView.showToast('\u91CD\u6784\u8BA1\u7B97\u5931\u8D25: ' + err.message, 'error');
        }
      });
  }

  function renderReconfigResult(satId, plan) {
    var container = document.getElementById('reconfig-result-' + satId);
    if (!container || !plan) return;

    var relaxBadge = '';
    if (plan.relaxation_level && plan.relaxation_level !== 'strict') {
      relaxBadge = ' <span style="font-size:10px;padding:2px 6px;background:#ffd70020;color:#ffd700;border-radius:3px;">' + plan.relaxation_level + '</span>';
    }

    var html = '<div class="eol-section" style="margin-top:8px">' +
      '<h5>\u91CD\u6784\u7ED3\u679C' + relaxBadge + '</h5>' +
      '<table>' +
        '<tr><td>\u8986\u76D6\u6062\u590D</td><td>' + plan.coverage_before_pct.toFixed(1) + '% \u2192 ' + plan.coverage_after_pct.toFixed(1) + '%</td></tr>' +
        '<tr><td>\u76F8\u4F4D\u8C03\u6574\u6570</td><td>' + plan.adjustments.length + '</td></tr>' +
        '<tr><td>\u603B\u0394V</td><td>' + plan.total_dv_m_s.toFixed(2) + ' m/s</td></tr>' +
        '<tr><td>\u603B\u71C3\u6599</td><td>' + plan.total_fuel_kg.toFixed(2) + ' kg</td></tr>' +
        '<tr><td>\u6267\u884C\u65F6\u95F4</td><td>' + plan.execution_time_hours.toFixed(1) + ' h</td></tr>' +
      '</table>';

    if (plan.adjustments && plan.adjustments.length > 0) {
      html += '<div class="deorbit-steps"><h5 style="font-size:10px;color:#6888b8;margin:6px 0 4px">\u76F8\u4F4D\u8C03\u6574</h5>';
      plan.adjustments.forEach(function(adj) {
        html += '<div class="deorbit-step">' +
          '<span class="step-num">' + adj.satellite_name + '</span> ' +
          '\u0394Phase=' + adj.delta_phase_deg.toFixed(2) + '\u00B0 ' +
          '\u0394V=' + adj.delta_v_m_s.toFixed(2) + ' m/s ' +
          'Fuel=' + adj.fuel_cost_kg.toFixed(3) + ' kg' +
        '</div>';
      });
      html += '</div>';
    }

    html += '</div>';
    container.innerHTML = html;
  }

  return {
    init: init,
    computeReconfig: computeReconfig,
    getReconfigPlans: getReconfigPlans,
    renderReconfigUI: renderReconfigUI,
    triggerCompute: triggerCompute,
    renderReconfigResult: renderReconfigResult
  };
})();
