import socket
import json
import math
import random
import time
import threading
import struct
import argparse
import os

MU = 398600.4418
RE = 6378.137
J2 = 1.08263e-3

NUM_SATS = 80
NUM_PLANES = 5
SATS_PER_PLANE = 16
BASE_SMA = RE + 550.0
INCLINATION_RAD = math.radians(53.0)
RAAN_SPACING = math.radians(72.0)
TA_SPACING = math.radians(22.5)

TELEMETRY_INTERVAL = 30.0
TLE_INTERVAL = 300.0
DEBRIS_TLE_INTERVAL = 600.0
SOLAR_STORM_INTERVAL = 900.0
UDP_HOST = os.environ.get("UDP_HOST", "127.0.0.1")
TELEMETRY_PORT = int(os.environ.get("TELEMETRY_PORT", "9090"))
TLE_PORT = int(os.environ.get("TLE_PORT", "9091"))
DEBRIS_PORT = int(os.environ.get("DEBRIS_PORT", "9092"))
SOLAR_STORM_PORT = int(os.environ.get("SOLAR_STORM_PORT", "9093"))
NUM_THREADS = 10
SATS_PER_THREAD = NUM_SATS // NUM_THREADS
NUM_DEBRIS = 200

DRAG_RATE = 0.01 / 86400.0
PROPELLANT_RATE = 0.001

PERTURBATION_ACTIVE = False
PERTURBATION_TYPE = None
COLLISION_INJECTED = False
COLLISION_TYPE = None
COLLISION_TIME = 300
START_TIME = None
DRAG_MULTIPLIER = 1.0
LOCK = threading.Lock()


def mean_motion_rad(a):
    return math.sqrt(MU / a ** 3)


def mean_motion_revday(a):
    return mean_motion_rad(a) * 86400.0 / (2.0 * math.pi)


def true_to_mean_anomaly(nu, e):
    e2 = 2.0 * math.atan2(
        math.sqrt(1.0 - e) * math.sin(nu / 2.0),
        math.sqrt(1.0 + e) * math.cos(nu / 2.0),
    )
    return e2 - e * math.sin(e2)


def orbital_to_eci(a, e, i, raan, omega, nu):
    p = a * (1.0 - e * e)
    r = p / (1.0 + e * math.cos(nu))
    xp = r * math.cos(nu)
    yp = r * math.sin(nu)
    h = math.sqrt(MU * p)
    vxp = -MU / h * math.sin(nu)
    vyp = MU / h * (e + math.cos(nu))
    co, so = math.cos(omega), math.sin(omega)
    cO, sO = math.cos(raan), math.sin(raan)
    ci, si = math.cos(i), math.sin(i)
    r11 = cO * co - sO * so * ci
    r12 = -cO * so - sO * co * ci
    r21 = sO * co + cO * so * ci
    r22 = -sO * so + cO * co * ci
    r31 = so * si
    r32 = co * si
    pos = (r11 * xp + r12 * yp, r21 * xp + r22 * yp, r31 * xp + r32 * yp)
    vel = (r11 * vxp + r12 * vyp, r21 * vxp + r22 * vyp, r31 * vxp + r32 * vyp)
    return pos, vel


def j2_raan_drift(a, e, i):
    n = mean_motion_rad(a)
    return -1.5 * n * J2 * (RE / a) ** 2 * math.cos(i) / (1.0 - e * e) ** 2


def tle_checksum(line):
    total = 0
    for c in line:
        if c.isdigit():
            total += int(c)
        elif c == "-":
            total += 1
    return total % 10


def bstar_to_tle_str(bstar):
    if bstar == 0:
        return "+00000-0"
    sign = "+" if bstar > 0 else "-"
    ab = abs(bstar)
    exp = math.floor(math.log10(ab))
    mantissa = ab / 10.0 ** (exp + 1)
    digits = int(round(mantissa * 100000))
    if digits >= 100000:
        digits = 99999
    return "{}{:05d}{:+01d}".format(sign, digits, exp + 1)


def generate_tle(sat):
    now = time.time()
    t = time.gmtime(now)
    ey = t.tm_year % 100
    ed = t.tm_yday + (t.tm_hour * 3600 + t.tm_min * 60 + t.tm_sec) / 86400.0
    nid = sat["norad_id"]
    inc = math.degrees(sat["inclination"])
    raan = math.degrees(sat["raan"]) % 360.0
    ecc = sat["eccentricity"]
    argp = math.degrees(sat["arg_perigee"]) % 360.0
    ma = math.degrees(sat["mean_anomaly"]) % 360.0
    mm = mean_motion_revday(sat["semi_major_axis"])
    ecc_str = "{:07d}".format(int(round(ecc * 1e7)))
    bs = bstar_to_tle_str(sat["bstar"])
    intl = "{:02d}{:03d}A".format(ey, t.tm_yday)
    line1_body = "1 {:05d}U {:8s} {:02d}{:012.8f}  .00000000  00000-0  {:8s} 0  9999".format(
        nid, intl, ey, ed, bs
    )
    line2_body = "2 {:05d} {:8.4f} {:8.4f} {:7s} {:8.4f} {:8.4f} {:11.8f}{:05d}".format(
        nid, inc, raan, ecc_str, argp, ma, mm, 0
    )
    line1 = line1_body[:68] + str(tle_checksum(line1_body[:68]))
    line2 = line2_body[:68] + str(tle_checksum(line2_body[:68]))
    return line1, line2


def build_tle_json(sat):
    l1, l2 = generate_tle(sat)
    now = time.time()
    t = time.gmtime(now)
    ey = t.tm_year % 100
    ed = t.tm_yday + (t.tm_hour * 3600 + t.tm_min * 60 + t.tm_sec) / 86400.0
    return json.dumps({
        "satellite_id": sat["satellite_id"],
        "timestamp": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "norad_id": str(sat["norad_id"]),
        "line1": l1,
        "line2": l2,
        "epoch_year": float(ey),
        "epoch_day": ed,
        "mean_motion": mean_motion_revday(sat["semi_major_axis"]),
        "eccentricity_tle": sat["eccentricity"],
        "inclination_tle": sat["inclination"],
        "raan_tle": sat["raan"],
        "arg_perigee_tle": sat["arg_perigee"],
        "mean_anomaly_tle": sat["mean_anomaly"],
        "bstar": sat["bstar"],
    })


def init_satellite(sat_id):
    plane = (sat_id - 1) // SATS_PER_PLANE
    index = (sat_id - 1) % SATS_PER_PLANE
    sma = BASE_SMA + random.uniform(-5, 5)
    ecc = 0.001 + random.uniform(-0.0005, 0.0005)
    nu = index * TA_SPACING + random.uniform(-0.01, 0.01)
    return {
        "satellite_id": sat_id,
        "norad_id": 40001 + sat_id,
        "plane": plane,
        "semi_major_axis": sma,
        "eccentricity": ecc,
        "inclination": INCLINATION_RAD,
        "raan": plane * RAAN_SPACING,
        "arg_perigee": 0.0,
        "true_anomaly": nu,
        "propellant": 50.0 + random.uniform(-5, 5),
        "quat_w": 1.0,
        "quat_x": 0.0,
        "quat_y": 0.0,
        "quat_z": 0.0,
        "quat_phase": 0.0,
        "bstar": random.uniform(0.0001, 0.001),
        "mean_anomaly": true_to_mean_anomaly(nu, ecc),
        "seq": 0,
    }


def check_perturbation(satellites, elapsed):
    global DRAG_MULTIPLIER, PERTURBATION_ACTIVE
    with LOCK:
        ptype = PERTURBATION_TYPE
    if ptype is None:
        return
    if ptype == "solar_storm" and elapsed > 60 and not PERTURBATION_ACTIVE:
        PERTURBATION_ACTIVE = True
        DRAG_MULTIPLIER = 10.0
        for sat in satellites:
            sat["bstar"] *= 10.0
        print("[PERTURBATION] Solar storm injected: drag x10, B* increased")
    elif ptype == "drag_increase" and elapsed > 60:
        ramp_duration = 300.0
        if elapsed < 60 + ramp_duration:
            progress = (elapsed - 60.0) / ramp_duration
            DRAG_MULTIPLIER = 1.0 + 4.0 * progress
            if not PERTURBATION_ACTIVE:
                PERTURBATION_ACTIVE = True
                print("[PERTURBATION] Gradual drag increase started: x{:.1f}".format(DRAG_MULTIPLIER))
        elif DRAG_MULTIPLIER < 5.0:
            DRAG_MULTIPLIER = 5.0
            print("[PERTURBATION] Drag increase complete: x5.0")


def check_collision_injection(satellites, elapsed):
    global COLLISION_INJECTED
    with LOCK:
        ctype = COLLISION_TYPE
        ctime = COLLISION_TIME
    if ctype is None or COLLISION_INJECTED:
        return
    if elapsed < ctime:
        return
    COLLISION_INJECTED = True
    if ctype == "head_on":
        s1 = satellites[0]
        s2 = satellites[1]
        avg_raan = (s1["raan"] + s2["raan"]) / 2.0
        avg_argp = (s1["arg_perigee"] + s2["arg_perigee"]) / 2.0
        target_sma = (s1["semi_major_axis"] + s2["semi_major_axis"]) / 2.0
        s1["raan"] = avg_raan
        s1["arg_perigee"] = avg_argp
        s1["semi_major_axis"] = target_sma
        s1["true_anomaly"] = s1["true_anomaly"] % (2.0 * math.pi)
        s2["raan"] = avg_raan + 0.00001
        s2["arg_perigee"] = avg_argp + 0.00001
        s2["semi_major_axis"] = target_sma + 0.001
        s2["true_anomaly"] = (s1["true_anomaly"] + math.pi) % (2.0 * math.pi)
        print("[COLLISION] Head-on encounter injected between SAT-001 and SAT-002")
    elif ctype == "crossing":
        s1 = satellites[0]
        s2 = satellites[40]
        crossing_raan = (s1["raan"] + s2["raan"]) / 2.0
        s1["raan"] = crossing_raan - 0.0001
        s2["raan"] = crossing_raan + 0.0001
        s1["semi_major_axis"] = BASE_SMA + 0.5
        s2["semi_major_axis"] = BASE_SMA - 0.5
        nu_offset = (s1["true_anomaly"] + math.pi / 4.0) % (2.0 * math.pi)
        s2["true_anomaly"] = nu_offset
        print("[COLLISION] Crossing encounter injected between SAT-001 and SAT-041")


def update_satellite(sat, dt):
    global DRAG_MULTIPLIER
    n = mean_motion_rad(sat["semi_major_axis"])
    sat["true_anomaly"] = (sat["true_anomaly"] + n * dt) % (2.0 * math.pi)
    sat["semi_major_axis"] -= DRAG_RATE * dt * DRAG_MULTIPLIER
    raan_drift = j2_raan_drift(sat["semi_major_axis"], sat["eccentricity"], sat["inclination"])
    sat["raan"] = (sat["raan"] + raan_drift * dt) % (2.0 * math.pi)
    sat["propellant"] -= PROPELLANT_RATE * (1.0 + random.uniform(-0.1, 0.1))
    sat["propellant"] = max(0.0, sat["propellant"])
    sat["quat_phase"] = (sat["quat_phase"] + 0.001 * dt) % (2.0 * math.pi)
    sat["quat_w"] = math.cos(sat["quat_phase"])
    sat["quat_x"] = 0.0
    sat["quat_y"] = 0.0
    sat["quat_z"] = math.sin(sat["quat_phase"])
    sat["mean_anomaly"] = true_to_mean_anomaly(sat["true_anomaly"], sat["eccentricity"])
    sat["seq"] = sat.get("seq", 0) + 1
    if PERTURBATION_ACTIVE and PERTURBATION_TYPE == "solar_storm":
        sat["semi_major_axis"] += random.uniform(-0.002, 0.002) * dt


def build_telemetry(sat):
    pos, vel = orbital_to_eci(
        sat["semi_major_axis"],
        sat["eccentricity"],
        sat["inclination"],
        sat["raan"],
        sat["arg_perigee"],
        sat["true_anomaly"],
    )
    return json.dumps(
        {
            "sequence_number": sat.get("seq", 0),
            "satellite_id": sat["satellite_id"],
            "timestamp": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
            "semi_major_axis": sat["semi_major_axis"],
            "eccentricity": sat["eccentricity"],
            "inclination": sat["inclination"],
            "raan": sat["raan"],
            "arg_perigee": sat["arg_perigee"],
            "true_anomaly": sat["true_anomaly"],
            "quat_w": sat["quat_w"],
            "quat_x": sat["quat_x"],
            "quat_y": sat["quat_y"],
            "quat_z": sat["quat_z"],
            "propellant_remaining": sat["propellant"],
            "position_x": pos[0],
            "position_y": pos[1],
            "position_z": pos[2],
            "velocity_x": vel[0],
            "velocity_y": vel[1],
            "velocity_z": vel[2],
        }
    )


def init_debris(debris_id):
    alt = random.uniform(300, 1200)
    sma = RE + alt
    ecc = random.uniform(0.0, 0.05)
    inc = random.uniform(0, math.pi)
    raan = random.uniform(0, 2.0 * math.pi)
    argp = random.uniform(0, 2.0 * math.pi)
    nu = random.uniform(0, 2.0 * math.pi)
    return {
        "debris_id": debris_id,
        "norad_id": 80001 + debris_id,
        "semi_major_axis": sma,
        "eccentricity": ecc,
        "inclination": inc,
        "raan": raan,
        "arg_perigee": argp,
        "true_anomaly": nu,
        "bstar": random.uniform(0.0001, 0.01),
        "rcs_m2": random.uniform(0.01, 10.0),
        "mean_anomaly": true_to_mean_anomaly(nu, ecc),
    }


def update_debris(deb, dt):
    n = mean_motion_rad(deb["semi_major_axis"])
    deb["true_anomaly"] = (deb["true_anomaly"] + n * dt) % (2.0 * math.pi)
    deb["semi_major_axis"] -= DRAG_RATE * dt * DRAG_MULTIPLIER * 2.0
    raan_drift = j2_raan_drift(deb["semi_major_axis"], deb["eccentricity"], deb["inclination"])
    deb["raan"] = (deb["raan"] + raan_drift * dt) % (2.0 * math.pi)
    deb["mean_anomaly"] = true_to_mean_anomaly(deb["true_anomaly"], deb["eccentricity"])


def build_debris_tle(deb):
    now = time.time()
    t = time.gmtime(now)
    ey = t.tm_year % 100
    ed = t.tm_yday + (t.tm_hour * 3600 + t.tm_min * 60 + t.tm_sec) / 86400.0
    inc = math.degrees(deb["inclination"])
    raan = math.degrees(deb["raan"]) % 360.0
    ecc = deb["eccentricity"]
    argp = math.degrees(deb["arg_perigee"]) % 360.0
    ma = math.degrees(deb["mean_anomaly"]) % 360.0
    mm = mean_motion_revday(deb["semi_major_axis"])
    ecc_str = "{:07d}".format(int(round(ecc * 1e7)))
    bs = bstar_to_tle_str(deb["bstar"])
    intl = "{:02d}{:03d}D".format(ey, t.tm_yday)
    nid = deb["norad_id"]
    line1_body = "1 {:05d}U {:8s} {:02d}{:012.8f}  .00000000  00000-0  {:8s} 0  9999".format(
        nid, intl, ey, ed, bs
    )
    line2_body = "2 {:05d} {:8.4f} {:8.4f} {:7s} {:8.4f} {:8.4f} {:11.8f}{:05d}".format(
        nid, inc, raan, ecc_str, argp, ma, mm, 0
    )
    line1 = line1_body[:68] + str(tle_checksum(line1_body[:68]))
    line2 = line2_body[:68] + str(tle_checksum(line2_body[:68]))
    return json.dumps({
        "debris_id": deb["debris_id"],
        "norad_id": str(deb["norad_id"]),
        "timestamp": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "line1": line1,
        "line2": line2,
        "epoch_year": float(ey),
        "epoch_day": ed,
        "mean_motion": mm,
        "eccentricity_tle": ecc,
        "inclination_tle": deb["inclination"],
        "raan_tle": deb["raan"],
        "arg_perigee_tle": deb["arg_perigee"],
        "mean_anomaly_tle": deb["mean_anomaly"],
        "bstar": deb["bstar"],
        "radar_cross_section": deb["rcs_m2"],
        "object_type": "debris",
    })


def generate_solar_storm_forecast():
    kp = random.choices(
        [random.uniform(0, 3), random.uniform(3, 5), random.uniform(5, 7), random.uniform(7, 9), random.uniform(9, 9.5)],
        weights=[0.4, 0.3, 0.15, 0.1, 0.05],
        k=1
    )[0]
    kp = round(kp, 1)
    f107 = 70.0 + kp * 20.0 + random.uniform(-10, 10)
    proton_flux = max(0.1, (kp - 3.0) * 10.0 + random.uniform(-5, 5)) if kp > 3 else 0.1
    electron_flux = max(0.01, (kp - 2.0) * 5.0 + random.uniform(-2, 2)) if kp > 2 else 0.01
    arrival_seconds = random.randint(300, 3600)
    duration_hours = random.uniform(1.0, 24.0)
    arrival_time = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(time.time() + arrival_seconds))
    return json.dumps({
        "kp_index": kp,
        "f107_flux": round(f107, 1),
        "proton_flux": round(proton_flux, 3),
        "electron_flux": round(electron_flux, 3),
        "arrival_time": arrival_time,
        "duration_hours": round(duration_hours, 1),
    })


def debris_worker(debris_list, deb_sock, stop_event):
    while not stop_event.is_set():
        cycle_start = time.time()
        for deb in debris_list:
            update_debris(deb, DEBRIS_TLE_INTERVAL)
        for deb in debris_list:
            msg = build_debris_tle(deb).encode("utf-8")
            try:
                deb_sock.sendto(msg, (UDP_HOST, DEBRIS_PORT))
            except OSError:
                pass
        elapsed = time.time() - cycle_start
        sleep_time = max(0, DEBRIS_TLE_INTERVAL - elapsed)
        if stop_event.wait(sleep_time):
            break


def solar_storm_worker(ss_sock, stop_event):
    while not stop_event.is_set():
        forecast = generate_solar_storm_forecast().encode("utf-8")
        try:
            ss_sock.sendto(forecast, (UDP_HOST, SOLAR_STORM_PORT))
        except OSError:
            pass
        sleep_time = SOLAR_STORM_INTERVAL + random.uniform(-60, 60)
        if stop_event.wait(max(60, sleep_time)):
            break


def worker(satellites, all_satellites, tel_sock, tle_sock, stop_event):
    global START_TIME
    last_tle_time = time.time()
    while not stop_event.is_set():
        cycle_start = time.time()
        if START_TIME is not None:
            elapsed = cycle_start - START_TIME
            check_perturbation(all_satellites, elapsed)
            check_collision_injection(all_satellites, elapsed)
        for sat in satellites:
            update_satellite(sat, TELEMETRY_INTERVAL)
            msg = build_telemetry(sat).encode("utf-8")
            try:
                tel_sock.sendto(msg, (UDP_HOST, TELEMETRY_PORT))
            except OSError:
                pass
        now = time.time()
        if now - last_tle_time >= TLE_INTERVAL:
            for sat in satellites:
                tle_msg = build_tle_json(sat).encode("utf-8")
                try:
                    tle_sock.sendto(tle_msg, (UDP_HOST, TLE_PORT))
                except OSError:
                    pass
            last_tle_time = now
        elapsed = time.time() - cycle_start
        sleep_time = max(0, TELEMETRY_INTERVAL - elapsed)
        if stop_event.wait(sleep_time):
            break


def main():
    global UDP_HOST, TELEMETRY_PORT, TLE_PORT, NUM_THREADS, SATS_PER_THREAD
    global PERTURBATION_TYPE, COLLISION_TYPE, COLLISION_TIME, NUM_SATS, TELEMETRY_INTERVAL
    global NUM_DEBRIS, DEBRIS_PORT, SOLAR_STORM_PORT

    parser = argparse.ArgumentParser(description="Satellite Constellation Simulator")
    parser.add_argument("--num-sats", type=int, default=80)
    parser.add_argument("--interval", type=float, default=30.0)
    parser.add_argument("--host", type=str, default=None)
    parser.add_argument("--telemetry-port", type=int, default=None)
    parser.add_argument("--tle-port", type=int, default=None)
    parser.add_argument("--debris-port", type=int, default=None)
    parser.add_argument("--solar-storm-port", type=int, default=None)
    parser.add_argument("--num-debris", type=int, default=200)
    parser.add_argument("--threads", type=int, default=10)
    parser.add_argument("--perturbation", type=str, default=None, choices=["solar_storm", "drag_increase"])
    parser.add_argument("--collision", type=str, default=None, choices=["head_on", "crossing"])
    parser.add_argument("--collision-time", type=int, default=300)
    args = parser.parse_args()

    NUM_SATS = args.num_sats
    TELEMETRY_INTERVAL = args.interval
    if args.host:
        UDP_HOST = args.host
    if args.telemetry_port:
        TELEMETRY_PORT = args.telemetry_port
    if args.tle_port:
        TLE_PORT = args.tle_port
    if args.debris_port:
        DEBRIS_PORT = args.debris_port
    if args.solar_storm_port:
        SOLAR_STORM_PORT = args.solar_storm_port
    NUM_DEBRIS = args.num_debris
    NUM_THREADS = args.threads
    SATS_PER_THREAD = NUM_SATS // NUM_THREADS
    PERTURBATION_TYPE = args.perturbation
    COLLISION_TYPE = args.collision
    COLLISION_TIME = args.collision_time

    satellites = [init_satellite(i + 1) for i in range(NUM_SATS)]
    tel_sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    tle_sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    deb_sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    ss_sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    stop_event = threading.Event()

    global START_TIME
    START_TIME = time.time()

    threads = []
    for t_idx in range(NUM_THREADS):
        start = t_idx * SATS_PER_THREAD
        end = min(start + SATS_PER_THREAD, NUM_SATS)
        group = satellites[start:end]
        th = threading.Thread(
            target=worker,
            args=(group, satellites, tel_sock, tle_sock, stop_event),
            daemon=True,
        )
        threads.append(th)
        th.start()

    debris_list = [init_debris(i + 1) for i in range(NUM_DEBRIS)]
    deb_thread = threading.Thread(
        target=debris_worker,
        args=(debris_list, deb_sock, stop_event),
        daemon=True,
    )
    threads.append(deb_thread)
    deb_thread.start()

    ss_thread = threading.Thread(
        target=solar_storm_worker,
        args=(ss_sock, stop_event),
        daemon=True,
    )
    threads.append(ss_thread)
    ss_thread.start()

    print(
        "Constellation simulator started: {} satellites, {} debris, {} threads, interval={}s".format(
            NUM_SATS, NUM_DEBRIS, NUM_THREADS, TELEMETRY_INTERVAL
        )
    )
    print(
        "Telemetry -> {}:{} | TLE -> {}:{} | Debris -> {}:{} | Storm -> {}:{}".format(
            UDP_HOST, TELEMETRY_PORT, UDP_HOST, TLE_PORT, UDP_HOST, DEBRIS_PORT, UDP_HOST, SOLAR_STORM_PORT
        )
    )
    if PERTURBATION_TYPE:
        print("Perturbation scenario: {}".format(PERTURBATION_TYPE))
    if COLLISION_TYPE:
        print("Collision scenario: {} at t={}s".format(COLLISION_TYPE, COLLISION_TIME))
    try:
        while True:
            time.sleep(1)
    except KeyboardInterrupt:
        print("\nShutting down...")
        stop_event.set()
        for th in threads:
            th.join(timeout=5)
    finally:
        tel_sock.close()
        tle_sock.close()
        deb_sock.close()
        ss_sock.close()
        print("Simulator stopped.")


if __name__ == "__main__":
    main()
