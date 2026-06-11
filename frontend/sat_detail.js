window.SatDetailView = (function() {
  var API_BASE = 'http://localhost:8080';
  var selectedSatelliteId = null;

  function showToast(msg, type) {
    var c = document.getElementById('toast-container');
    var t = document.createElement('div');
    t.className = 'toast ' + (type || 'info');
    t.textContent = msg;
    c.appendChild(t);
    requestAnimationFrame(function() { t.classList.add('show'); });
    setTimeout(function() {
      t.classList.remove('show');
      setTimeout(function() { c.removeChild(t); }, 300);
    }, 3000);
  }

  function riskColorCSS(level) {
    if (level === 'danger') return '#ff4444';
    if (level === 'warning') return '#ffd700';
    return '#4ecdc4';
  }

  function initUI() {
    document.getElementById('detail-close').addEventListener('click', closeDetailPanel);

    var toggleBtn = document.getElementById('alert-panel-toggle');
    var alertPanel = document.getElementById('alert-panel');
    var panelCollapsed = false;
    toggleBtn.addEventListener('click', function() {
      panelCollapsed = !panelCollapsed;
      alertPanel.classList.toggle('collapsed', panelCollapsed);
      toggleBtn.innerHTML = panelCollapsed ? '&#x25C0;' : '&#x25B6;';
    });
  }

  function openDetailPanel(satId) {
    selectedSatelliteId = satId;
    var sat = window.Sat3DViewer.getSatData(satId);
    if (!sat) return;

    document.getElementById('detail-title').textContent = sat.name + ' (SAT-' + satId + ')';
    var content = document.getElementById('detail-content');
    content.innerHTML = '';

    var risk = sat.collision_risk_level;
    content.innerHTML +=
      '<div class="detail-section">' +
        '<h4>碰撞风险</h4>' +
        '<span class="risk-badge ' + risk + '">' + risk.toUpperCase() + '</span>' +
      '</div>';

    var oe = sat.orbital_elements;
    content.innerHTML +=
      '<div class="detail-section">' +
        '<h4>轨道根数</h4>' +
        '<table class="detail-table">' +
          '<tr><td>半长轴 (a)</td><td>' + oe.semi_major_axis.toFixed(2) + ' km</td></tr>' +
          '<tr><td>离心率 (e)</td><td>' + oe.eccentricity.toFixed(6) + '</td></tr>' +
          '<tr><td>轨道倾角 (i)</td><td>' + (oe.inclination * 180 / Math.PI).toFixed(4) + '\u00B0</td></tr>' +
          '<tr><td>升交点赤经 (\u03A9)</td><td>' + (oe.raan * 180 / Math.PI).toFixed(4) + '\u00B0</td></tr>' +
          '<tr><td>近地点幅角 (\u03C9)</td><td>' + (oe.arg_perigee * 180 / Math.PI).toFixed(4) + '\u00B0</td></tr>' +
          '<tr><td>真近点角 (\u03BD)</td><td>' + (oe.true_anomaly * 180 / Math.PI).toFixed(4) + '\u00B0</td></tr>' +
        '</table>' +
      '</div>';

    var pos = sat.current_position;
    var vel = sat.velocity;
    content.innerHTML +=
      '<div class="detail-section">' +
        '<h4>位置 / 速度 (ECI)</h4>' +
        '<table class="detail-table">' +
          '<tr><td>位置 X</td><td>' + pos.x.toFixed(2) + ' km</td></tr>' +
          '<tr><td>位置 Y</td><td>' + pos.y.toFixed(2) + ' km</td></tr>' +
          '<tr><td>位置 Z</td><td>' + pos.z.toFixed(2) + ' km</td></tr>' +
          '<tr><td>速度 X</td><td>' + vel.x.toFixed(3) + ' km/s</td></tr>' +
          '<tr><td>速度 Y</td><td>' + vel.y.toFixed(3) + ' km/s</td></tr>' +
          '<tr><td>速度 Z</td><td>' + vel.z.toFixed(3) + ' km/s</td></tr>' +
        '</table>' +
      '</div>';

    var prop = sat.propellant;
    var propPct = Math.max(0, Math.min(100, prop.remaining));
    var propColor = propPct > 50 ? '#4ecdc4' : propPct > 20 ? '#ffd700' : '#ff4444';
    content.innerHTML +=
      '<div class="detail-section">' +
        '<h4>推进剂</h4>' +
        '<table class="detail-table">' +
          '<tr><td>剩余</td><td>' + prop.remaining.toFixed(1) + '%</td></tr>' +
          '<tr><td>消耗速率</td><td>' + prop.consumption_rate.toFixed(4) + ' %/h</td></tr>' +
          '<tr><td>预计寿命</td><td>' + prop.estimated_lifetime_hours.toFixed(0) + ' h</td></tr>' +
        '</table>' +
        '<div class="propellant-bar-bg"><div class="propellant-bar-fill" style="width:' + propPct + '%;background:' + propColor + '"></div></div>' +
      '</div>';

    var chartDiv = document.createElement('div');
    chartDiv.className = 'detail-section';
    chartDiv.innerHTML = '<h4>推进剂消耗趋势 (24h)</h4><canvas id="propellant-chart"></canvas>';
    content.appendChild(chartDiv);
    loadPropellantChart(satId);

    var telemDiv = document.createElement('div');
    telemDiv.className = 'detail-section';
    telemDiv.innerHTML = '<h4>遥测历史 (1h)</h4><div id="telemetry-table-container">加载中...</div>';
    content.appendChild(telemDiv);
    loadTelemetryTable(satId);

    var eolDiv = document.createElement('div');
    eolDiv.className = 'detail-section';
    eolDiv.innerHTML = '<h4>寿命末期处置</h4><div id="eol-container">加载中...</div>';
    content.appendChild(eolDiv);
    loadEolReport(satId);

    var reconfigDiv = document.createElement('div');
    reconfigDiv.className = 'detail-section';
    reconfigDiv.innerHTML = '<h4>星座重构</h4><div id="reconfig-container"></div>';
    content.appendChild(reconfigDiv);
    loadReconfigUI(satId, sat);

    document.getElementById('detail-panel').classList.add('open');
  }

  function closeDetailPanel() {
    document.getElementById('detail-panel').classList.remove('open');
    selectedSatelliteId = null;
  }

  function loadPropellantChart(satId) {
    fetch(API_BASE + '/api/satellites/' + satId + '/propellant?hours=24')
      .then(function(r) { return r.json(); })
      .then(function(data) {
        drawPropellantChart(data);
      })
      .catch(function() {
        var canvas = document.getElementById('propellant-chart');
        if (canvas) {
          var ctx = canvas.getContext('2d');
          ctx.fillStyle = '#6888b8';
          ctx.font = '12px sans-serif';
          ctx.textAlign = 'center';
          ctx.fillText('数据加载失败', canvas.width / 2, canvas.height / 2);
        }
      });
  }

  function drawPropellantChart(data) {
    var canvas = document.getElementById('propellant-chart');
    if (!canvas) return;
    var dpr = window.devicePixelRatio || 1;
    var rect = canvas.getBoundingClientRect();
    canvas.width = rect.width * dpr;
    canvas.height = rect.height * dpr;
    var ctx = canvas.getContext('2d');
    ctx.scale(dpr, dpr);
    var w = rect.width;
    var h = rect.height;

    ctx.fillStyle = 'rgba(5,5,30,0.6)';
    ctx.fillRect(0, 0, w, h);

    if (!data || data.length === 0) {
      ctx.fillStyle = '#6888b8';
      ctx.font = '11px sans-serif';
      ctx.textAlign = 'center';
      ctx.fillText('暂无数据', w / 2, h / 2);
      return;
    }

    var pad = { top: 10, right: 10, bottom: 20, left: 35 };
    var plotW = w - pad.left - pad.right;
    var plotH = h - pad.top - pad.bottom;

    var propValues = data.map(function(d) { return d.propellant_remaining; });
    var minVal = Math.min.apply(null, propValues);
    var maxVal = Math.max.apply(null, propValues);
    var range = maxVal - minVal;
    if (range < 0.1) { minVal -= 1; maxVal += 1; range = maxVal - minVal; }

    ctx.strokeStyle = 'rgba(100,140,255,0.1)';
    ctx.lineWidth = 0.5;
    for (var gi = 0; gi <= 4; gi++) {
      var gy = pad.top + (gi / 4) * plotH;
      ctx.beginPath();
      ctx.moveTo(pad.left, gy);
      ctx.lineTo(pad.left + plotW, gy);
      ctx.stroke();
      ctx.fillStyle = '#6888b8';
      ctx.font = '9px sans-serif';
      ctx.textAlign = 'right';
      var gVal = maxVal - (gi / 4) * range;
      ctx.fillText(gVal.toFixed(1) + '%', pad.left - 4, gy + 3);
    }

    ctx.beginPath();
    ctx.strokeStyle = '#4ecdc4';
    ctx.lineWidth = 1.5;
    data.forEach(function(d, i) {
      var x = pad.left + (i / (data.length - 1)) * plotW;
      var y = pad.top + (1 - (d.propellant_remaining - minVal) / range) * plotH;
      if (i === 0) ctx.moveTo(x, y);
      else ctx.lineTo(x, y);
    });
    ctx.stroke();

    var grad = ctx.createLinearGradient(0, pad.top, 0, pad.top + plotH);
    grad.addColorStop(0, 'rgba(78,205,196,0.15)');
    grad.addColorStop(1, 'rgba(78,205,196,0.0)');
    ctx.lineTo(pad.left + plotW, pad.top + plotH);
    ctx.lineTo(pad.left, pad.top + plotH);
    ctx.closePath();
    ctx.fillStyle = grad;
    ctx.fill();

    if (data.length > 0) {
      var lastTime = new Date(data[data.length - 1].timestamp);
      var firstTime = new Date(data[0].timestamp);
      ctx.fillStyle = '#6888b8';
      ctx.font = '9px sans-serif';
      ctx.textAlign = 'center';
      ctx.fillText(firstTime.toLocaleTimeString(), pad.left, h - 4);
      ctx.fillText(lastTime.toLocaleTimeString(), pad.left + plotW, h - 4);
    }
  }

  function loadTelemetryTable(satId) {
    fetch(API_BASE + '/api/satellites/' + satId + '/telemetry?hours=1')
      .then(function(r) { return r.json(); })
      .then(function(data) {
        renderTelemetryTable(data);
      })
      .catch(function() {
        var c = document.getElementById('telemetry-table-container');
        if (c) c.innerHTML = '<div style="color:#6888b8;font-size:11px;padding:8px">数据加载失败</div>';
      });
  }

  function renderTelemetryTable(data) {
    var c = document.getElementById('telemetry-table-container');
    if (!c) return;
    if (!data || data.length === 0) {
      c.innerHTML = '<div style="color:#6888b8;font-size:11px;padding:8px">暂无遥测数据</div>';
      return;
    }

    var html = '<table class="telemetry-table">' +
      '<thead><tr><th>时间</th><th>SMA (km)</th><th>离心率</th><th>推进剂</th></tr></thead><tbody>';

    data.slice().reverse().forEach(function(d) {
      var ts = d.timestamp ? new Date(d.timestamp).toLocaleTimeString() : '--';
      var sma = d.semi_major_axis != null ? d.semi_major_axis.toFixed(2) : '--';
      var ecc = d.eccentricity != null ? d.eccentricity.toFixed(6) : '--';
      var prop = d.propellant_remaining != null ? d.propellant_remaining.toFixed(1) + '%' : '--';
      html += '<tr><td>' + ts + '</td><td>' + sma + '</td><td>' + ecc + '</td><td>' + prop + '</td></tr>';
    });

    html += '</tbody></table>';
    c.innerHTML = html;
  }

  function loadAlerts() {
    fetch(API_BASE + '/api/alerts')
      .then(function(r) { return r.json(); })
      .then(function(alerts) {
        renderAlertPanel(alerts);
      })
      .catch(function(err) {
        console.error('Failed to load alerts:', err);
      });
  }

  function renderAlertPanel(alerts) {
    var list = document.getElementById('alert-list');
    list.innerHTML = '';
    var activeAlerts = alerts.filter(function(a) { return a.alert_level > 0; });
    document.getElementById('alert-count-badge').textContent = activeAlerts.length;
    document.getElementById('stat-alerts').textContent = activeAlerts.length;

    if (activeAlerts.length === 0) {
      list.innerHTML = '<div style="padding:20px;text-align:center;color:#6888b8;font-size:12px">暂无活跃碰撞预警</div>';
      return;
    }

    activeAlerts.sort(function(a, b) { return b.alert_level - a.alert_level; });

    activeAlerts.forEach(function(alert) {
      var card = document.createElement('div');
      card.className = 'alert-card level-' + alert.alert_level;

      var probStr = alert.collision_probability < 0.001
        ? alert.collision_probability.toExponential(2)
        : alert.collision_probability.toFixed(4);

      var badgeClass = alert.alert_level === 2 ? 'level-2' : 'level-1';
      var badgeText = alert.alert_level === 2 ? 'DANGER' : 'WARNING';

      var tcaStr = alert.tca ? new Date(alert.tca).toLocaleString() : '--';

      var debrisBadge = '';
      if (window.DebrisAvoider) {
        debrisBadge = window.DebrisAvoider.renderDebrisAlertBadge(alert);
      } else {
        debrisBadge = alert.satellite_name_2 && alert.satellite_name_2.indexOf('DEBRIS-') === 0
          ? '<span class="alert-badge debris-badge">\u26A0 DEBRIS</span>'
          : '';
      }

      card.innerHTML =
        '<div class="alert-pair">' +
          alert.satellite_name_1 + ' \u2194 ' + alert.satellite_name_2 +
          debrisBadge +
          '<span class="alert-badge ' + badgeClass + '">' + badgeText + '</span>' +
        '</div>' +
        '<div class="alert-detail">' +
          'TCA: <span>' + tcaStr + '</span><br>' +
          '最小距离: <span>' + alert.miss_distance.toFixed(1) + ' km</span><br>' +
          '碰撞概率: <span>' + probStr + '</span>' +
        '</div>';

      if (alert.alert_level === 2) {
        var btn = document.createElement('button');
        btn.className = 'btn-avoidance';
        btn.textContent = alert.maneuver_planned ? '规避机动已规划' : '计算规避机动';
        btn.disabled = alert.maneuver_planned;
        btn.addEventListener('click', function() {
          computeAvoidance(alert.alert_id, btn);
        });
        card.appendChild(btn);
      }

      list.appendChild(card);
    });
  }

  function computeAvoidance(alertId, btn) {
    btn.disabled = true;
    btn.textContent = '计算中...';
    fetch(API_BASE + '/api/compute-avoidance/' + alertId, { method: 'POST' })
      .then(function(r) {
        if (!r.ok) throw new Error('HTTP ' + r.status);
        return r.json();
      })
      .then(function(data) {
        btn.textContent = '规避机动已规划';
        showToast('规避机动计算完成', 'success');
        loadAlerts();
      })
      .catch(function(err) {
        btn.disabled = false;
        btn.textContent = '计算规避机动';
        showToast('规避机动计算失败: ' + err.message, 'error');
      });
  }

  function loadOverview() {
    fetch(API_BASE + '/api/constellation/overview')
      .then(function(r) { return r.json(); })
      .then(function(data) {
        document.getElementById('stat-total').textContent = data.total_satellites;
        document.getElementById('stat-alerts').textContent = data.active_alerts;
        document.getElementById('stat-propellant').textContent = data.avg_propellant.toFixed(1) + '%';
        document.getElementById('stat-coverage').textContent = data.coverage_status;
        var debrisEl = document.getElementById('stat-debris');
        if (debrisEl) debrisEl.textContent = (data.debris_count || 0);
        if (data.active_storm) {
          var statStorm = document.getElementById('stat-storm');
          if (statStorm) {
            statStorm.textContent = '风暴活跃';
            statStorm.style.color = '#ff8800';
          }
        }
      })
      .catch(function(err) {
        console.error('Failed to load overview:', err);
      });
  }

  function loadEolReport(satId) {
    if (window.EolPlanner) {
      window.EolPlanner.getEolReport(satId)
        .then(function(report) {
          renderEolReport(report);
        })
        .catch(function() {
          var c = document.getElementById('eol-container');
          if (c) c.innerHTML = '<div style="color:#6888b8;font-size:11px;padding:4px">\u62A5\u544A\u52A0\u8F7D\u5931\u8D25</div>';
        });
      return;
    }
    fetch(API_BASE + '/api/satellites/' + satId + '/eol-report')
      .then(function(r) { return r.json(); })
      .then(function(report) {
        renderEolReport(report);
      })
      .catch(function() {
        var c = document.getElementById('eol-container');
        if (c) c.innerHTML = '<div style="color:#6888b8;font-size:11px;padding:4px">\u62A5\u544A\u52A0\u8F7D\u5931\u8D25</div>';
      });
  }

  function renderEolReport(report) {
    var c = document.getElementById('eol-container');
    if (!c) return;

    if (window.EolPlanner) {
      window.EolPlanner.renderEolReport(c, report);
    } else {
      var statusColor = {
        'nominal': '#4ecdc4',
        'monitoring': '#ffd700',
        'controlled_deorbit_required': '#ff8800',
        'uncontrolled_reentry_risk': '#ff4444',
        'unknown': '#6888b8'
      }[report.disposal_status] || '#6888b8';

      var reentryDate = report.predicted_reentry_date ? new Date(report.predicted_reentry_date).toLocaleDateString() : '--';
      var html = '<div class="eol-section">' +
        '<h5>处置状态: <span style="color:' + statusColor + '">' + report.disposal_status + '</span></h5>' +
        '<table>' +
          '<tr><td>距再入天数</td><td>' + (report.days_to_reentry < 99999 ? report.days_to_reentry.toFixed(0) + ' 天' : '> 100年') + '</td></tr>' +
          '<tr><td>预测再入日期</td><td>' + reentryDate + '</td></tr>' +
          '<tr><td>轨道衰减率</td><td>' + report.orbit_decay_rate_km_day.toFixed(4) + ' km/天</td></tr>' +
          '<tr><td>落区纬度</td><td>' + report.predicted_landing_latitude.toFixed(2) + '\u00B0</td></tr>' +
          '<tr><td>落区经度</td><td>' + report.predicted_landing_longitude.toFixed(2) + '\u00B0</td></tr>' +
          '<tr><td>落区不确定性</td><td>' + report.landing_uncertainty_km.toFixed(0) + ' km</td></tr>' +
          '<tr><td>离轨ΔV</td><td>' + report.deorbit_dv_required.toFixed(2) + ' m/s</td></tr>' +
          '<tr><td>离轨燃料</td><td>' + report.deorbit_fuel_required.toFixed(2) + ' kg</td></tr>' +
          '<tr><td>离轨可行</td><td style="color:' + (report.deorbit_feasible ? '#4ecdc4' : '#ff4444') + '">' + (report.deorbit_feasible ? '是' : '否') + '</td></tr>' +
        '</table>' +
      '</div>';

      c.innerHTML = html;
    }

    var btnContainer = document.createElement('div');
    btnContainer.style.cssText = 'margin-top:8px;display:flex;gap:6px;flex-wrap:wrap';
    var gtBtn = document.createElement('button');
    gtBtn.className = 'reconfig-btn';
    gtBtn.textContent = 'Load Ground Track';
    gtBtn.addEventListener('click', function() { loadGroundTrack(report.satellite_id); });
    var stormBtn = document.createElement('button');
    stormBtn.className = 'reconfig-btn';
    stormBtn.textContent = 'Storm-Adjusted EOL';
    stormBtn.addEventListener('click', function() { loadStormEolReport(report.satellite_id); });
    btnContainer.appendChild(gtBtn);
    btnContainer.appendChild(stormBtn);
    c.appendChild(btnContainer);

    var gtDiv = document.createElement('div');
    gtDiv.id = 'ground-track-container-' + report.satellite_id;
    c.appendChild(gtDiv);

    var stormDiv = document.createElement('div');
    stormDiv.id = 'storm-eol-container-' + report.satellite_id;
    c.appendChild(stormDiv);

    loadDeorbitPlan(report.satellite_id);
  }

  function loadGroundTrack(satId) {
    var c = document.getElementById('ground-track-container-' + satId);
    if (!c) return;
    c.innerHTML = '<div style="color:#6888b8;font-size:11px;padding:4px">加载地面轨迹数据...</div>';

    fetch(API_BASE + '/api/satellites/' + satId + '/ground-track')
      .then(function(r) {
        if (!r.ok) throw new Error('HTTP ' + r.status);
        return r.json();
      })
      .then(function(data) {
        if (!data || !Array.isArray(data) || data.length === 0) {
          c.innerHTML = '<div style="color:#6888b8;font-size:11px;padding:4px">暂无地面轨迹数据</div>';
          return;
        }
        var html = '<h5 style="font-size:10px;color:#6888b8;margin:6px 0 4px">地面轨迹</h5>' +
          '<table class="telemetry-table">' +
          '<thead><tr><th>时间偏移(天)</th><th>纬度(\u00B0)</th><th>经度(\u00B0)</th><th>高度(km)</th></tr></thead><tbody>';
        data.forEach(function(p) {
          html += '<tr>' +
            '<td>' + (p.time_offset_days != null ? p.time_offset_days.toFixed(2) : '--') + '</td>' +
            '<td>' + (p.latitude != null ? p.latitude.toFixed(4) : '--') + '</td>' +
            '<td>' + (p.longitude != null ? p.longitude.toFixed(4) : '--') + '</td>' +
            '<td>' + (p.altitude_km != null ? p.altitude_km.toFixed(2) : '--') + '</td>' +
          '</tr>';
        });
        html += '</tbody></table>';
        c.innerHTML = html;
      })
      .catch(function(err) {
        c.innerHTML = '<div style="color:#ff4444;font-size:11px;padding:4px">地面轨迹加载失败: ' + err.message + '</div>';
      });
  }

  function loadStormEolReport(satId) {
    var c = document.getElementById('storm-eol-container-' + satId);
    if (!c) return;
    c.innerHTML = '<div style="color:#6888b8;font-size:11px;padding:4px">加载风暴调整EOL报告...</div>';

    fetch(API_BASE + '/api/satellites/' + satId + '/eol-report-storm')
      .then(function(r) {
        if (!r.ok) throw new Error('HTTP ' + r.status);
        return r.json();
      })
      .then(function(report) {
        var reentryDate = report.predicted_reentry_date ? new Date(report.predicted_reentry_date).toLocaleDateString() : '--';
        var html = '<h5 style="font-size:10px;color:#ff8800;margin:6px 0 4px">风暴调整 EOL 报告</h5>' +
          '<table class="detail-table">' +
            '<tr><td>处置状态</td><td style="color:#ff8800">' + (report.disposal_status || '--') + '</td></tr>' +
            '<tr><td>距再入天数</td><td>' + (report.days_to_reentry < 99999 ? report.days_to_reentry.toFixed(0) + ' 天' : '> 100年') + '</td></tr>' +
            '<tr><td>预测再入日期</td><td>' + reentryDate + '</td></tr>' +
            '<tr><td>轨道衰减率</td><td>' + (report.orbit_decay_rate_km_day != null ? report.orbit_decay_rate_km_day.toFixed(4) + ' km/天' : '--') + '</td></tr>' +
            '<tr><td>离轨ΔV</td><td>' + (report.deorbit_dv_required != null ? report.deorbit_dv_required.toFixed(2) + ' m/s' : '--') + '</td></tr>' +
            '<tr><td>离轨燃料</td><td>' + (report.deorbit_fuel_required != null ? report.deorbit_fuel_required.toFixed(2) + ' kg' : '--') + '</td></tr>' +
            '<tr><td>离轨可行</td><td style="color:' + (report.deorbit_feasible ? '#4ecdc4' : '#ff4444') + '">' + (report.deorbit_feasible ? '是' : '否') + '</td></tr>' +
          '</table>';
        c.innerHTML = html;
      })
      .catch(function(err) {
        c.innerHTML = '<div style="color:#ff4444;font-size:11px;padding:4px">风暴EOL报告加载失败: ' + err.message + '</div>';
      });
  }

  function loadDeorbitPlan(satId) {
    fetch(API_BASE + '/api/satellites/' + satId + '/deorbit-plan')
      .then(function(r) { return r.json(); })
      .then(function(plan) {
        if (plan.steps && plan.steps.length > 0) {
          renderDeorbitSteps(plan);
        }
      })
      .catch(function() {});
  }

  function renderDeorbitSteps(plan) {
    var c = document.getElementById('eol-container');
    if (!c) return;

    var html = '<div class="deorbit-steps"><h5 style="font-size:10px;color:#6888b8;margin:6px 0 4px">离轨机动序列</h5>';
    plan.steps.forEach(function(step) {
      html += '<div class="deorbit-step">' +
        '<span class="step-num">Step ' + step.step_number + '</span> ' +
        step.description +
        (step.delta_v_m_s > 0 ? ' | ΔV=' + step.delta_v_m_s.toFixed(2) + ' m/s' : '') +
        (step.fuel_cost_kg > 0 ? ' | Fuel=' + step.fuel_cost_kg.toFixed(2) + ' kg' : '') +
        (step.wait_days > 0 ? ' | Wait=' + step.wait_days.toFixed(0) + 'd' : '') +
      '</div>';
    });
    html += '</div>';
    c.innerHTML += html;
  }

  function loadReconfigUI(satId, sat) {
    var c = document.getElementById('reconfig-container');
    if (!c) return;

    if (window.ConstellationReconfig) {
      window.ConstellationReconfig.renderReconfigUI(c, satId);
    } else {
      c.innerHTML = '<div style="font-size:11px;color:#8899bb;margin-bottom:6px">标记此卫星为失效并计算星座重构方案</div>' +
        '<button class="reconfig-btn" id="reconfig-btn-' + satId + '" onclick="window.SatDetailView.computeReconfig(' + satId + ')">计算重构方案</button>' +
        '<div id="reconfig-result-' + satId + '"></div>';
    }
  }

  function computeReconfig(satId) {
    if (window.ConstellationReconfig) {
      window.ConstellationReconfig.triggerCompute(satId);
      return;
    }

    var btn = document.getElementById('reconfig-btn-' + satId);
    if (btn) {
      btn.disabled = true;
      btn.textContent = '计算中...';
    }

    fetch(API_BASE + '/api/constellation/reconfig', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ failed_satellite_ids: [satId] })
    })
      .then(function(r) {
        if (!r.ok) throw new Error('HTTP ' + r.status);
        return r.json();
      })
      .then(function(plan) {
        renderReconfigResult(satId, plan);
        showToast('星座重构方案计算完成', 'success');
      })
      .catch(function(err) {
        if (btn) {
          btn.disabled = false;
          btn.textContent = '计算重构方案';
        }
        showToast('重构计算失败: ' + err.message, 'error');
      });
  }

  function renderReconfigResult(satId, plan) {
    if (window.ConstellationReconfig) {
      window.ConstellationReconfig.renderReconfigResult(satId, plan);
      return;
    }

    var c = document.getElementById('reconfig-result-' + satId);
    if (!c) return;

    var html = '<div class="eol-section" style="margin-top:8px">' +
      '<h5>重构结果</h5>' +
      '<table>' +
        '<tr><td>覆盖恢复</td><td>' + plan.coverage_before_pct.toFixed(1) + '% → ' + plan.coverage_after_pct.toFixed(1) + '%</td></tr>' +
        '<tr><td>相位调整数</td><td>' + plan.adjustments.length + '</td></tr>' +
        '<tr><td>总ΔV</td><td>' + plan.total_dv_m_s.toFixed(2) + ' m/s</td></tr>' +
        '<tr><td>总燃料</td><td>' + plan.total_fuel_kg.toFixed(2) + ' kg</td></tr>' +
        '<tr><td>执行时间</td><td>' + plan.execution_time_hours.toFixed(1) + ' h</td></tr>' +
      '</table>';

    if (plan.adjustments && plan.adjustments.length > 0) {
      html += '<div class="deorbit-steps"><h5 style="font-size:10px;color:#6888b8;margin:6px 0 4px">相位调整</h5>';
      plan.adjustments.forEach(function(adj) {
        html += '<div class="deorbit-step">' +
          '<span class="step-num">' + adj.satellite_name + '</span> ' +
          'ΔPhase=' + adj.delta_phase_deg.toFixed(2) + '\u00B0 ' +
          'ΔV=' + adj.delta_v_m_s.toFixed(2) + ' m/s ' +
          'Fuel=' + adj.fuel_cost_kg.toFixed(3) + ' kg' +
        '</div>';
      });
      html += '</div>';
    }

    html += '</div>';
    c.innerHTML = html;
  }

  function updateStormBanner(stormStatus) {
    if (window.SpaceWeatherResponder) {
      window.SpaceWeatherResponder.updateStormBanner(stormStatus);
      return;
    }

    var banner = document.getElementById('storm-banner');
    var statStorm = document.getElementById('stat-storm');

    if (!stormStatus || !stormStatus.active_storm) {
      if (banner) banner.classList.remove('active');
      if (statStorm) {
        statStorm.textContent = '正常';
        statStorm.style.color = '#4ecdc4';
      }
      return;
    }

    var storm = stormStatus.active_storm;
    if (banner) {
      banner.classList.add('active');
      var classBadge = document.getElementById('storm-class-badge');
      if (classBadge) {
        classBadge.textContent = storm.storm_class + '级';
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
      statStorm.textContent = storm.storm_class + '级 Kp=' + storm.kp_index.toFixed(1);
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
        uncSpan.textContent = '不确定性倍率: ' + stormStatus.uncertainty_scale.toFixed(2);
        banner.appendChild(uncSpan);
      }
    }

    fetch(API_BASE + '/api/solar-storm/attitude-commands')
      .then(function(r) {
        if (!r.ok) throw new Error('HTTP ' + r.status);
        return r.json();
      })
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
        var html = '<span style="color:#ff8800">姿态指令:</span> ';
        data.forEach(function(cmd, i) {
          html += 'SAT-' + String(cmd.satellite_id).padStart(3, '0') + ': ' + cmd.command + ' (' + cmd.reason + ')' + (i < data.length - 1 ? ' | ' : '');
        });
        cmdDiv.innerHTML = html;
      })
      .catch(function() {});
  }

  return {
    init: initUI,
    openDetailPanel: openDetailPanel,
    closeDetailPanel: closeDetailPanel,
    loadAlerts: loadAlerts,
    loadOverview: loadOverview,
    computeReconfig: computeReconfig,
    updateStormBanner: updateStormBanner,
    showToast: showToast,
    startAutoRefresh: function() {
      setInterval(function() {
        loadOverview();
        loadAlerts();
      }, 30000);

      if (window.SpaceWeatherResponder) {
        window.SpaceWeatherResponder.startAutoRefresh(60000);
      } else {
        setInterval(function() {
          fetch(API_BASE + '/api/solar-storm/status')
            .then(function(r) { return r.json(); })
            .then(function(status) {
              updateStormBanner(status);
            })
            .catch(function() {});
        }, 60000);
      }
    }
  };
})();
