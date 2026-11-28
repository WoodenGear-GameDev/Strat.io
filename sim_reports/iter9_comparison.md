# Stratio Simulation Comparison — Iteration 9

Параметры прогона: `16 seeds × 15m`, `16 bots`, `seed-start 1000`.
- **Baseline:** `sim_reports/iter8.json`
- **Iter 9:** `sim_reports/iter9.json` (сырой лог: `sim_reports/iter9_report.txt`)

## 1. Archetype Matrix

| Profile | Slots | Top3% (Iter8 -> Iter9) | Top3/Slot% (Iter8 -> Iter9) | Combat% (Iter8 -> Iter9) | MedScore (Iter8 -> Iter9) | Kills (Iter8 -> Iter9) | Deaths (Iter8 -> Iter9) | Lives (Iter8 -> Iter9) | K/D (Iter8 -> Iter9) |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TurretDropper | 3 | 6.0% -> 5.0% (-1.1%) | 2.01% -> 1.65% (-0.36%) | 67.2% -> 66.1% | 1903 -> 922 (-981) | 30 -> 32 | 28 -> 25 | 76 -> 73 | 1.07 -> 1.28 |
| SwarmSiege | 3 | 42.4% -> 38.9% (-3.4%) | 14.12% -> 12.98% (-1.14%) | 80.8% -> 79.5% | 1181 -> 905 (-276) | 82 -> 73 | 62 -> 65 | 110 -> 113 | 1.32 -> 1.12 |
| TempoHybrid | 2 | 8.5% -> 10.6% (+2.1%) | 4.23% -> 5.29% (+1.06%) | 79.2% -> 77.9% | 860 -> 736 (-124) | 28 -> 29 | 42 -> 42 | 74 -> 74 | 0.67 -> 0.69 |
| BorderBully | 2 | 2.0% -> 6.6% (+4.6%) | 1.00% -> 3.30% (+2.31%) | 76.0% -> 74.7% | 618 -> 510 (-108) | 12 -> 22 | 42 -> 34 | 74 -> 66 | 0.29 -> 0.65 |
| Opportunist | 2 | 21.3% -> 20.6% (-0.6%) | 10.65% -> 10.32% (-0.32%) | 81.5% -> 81.6% | 1039 -> 761 (-278) | 36 -> 24 | 39 -> 37 | 71 -> 69 | 0.92 -> 0.65 |
| NodeSniper | 2 | 18.3% -> 16.7% (-1.6%) | 9.17% -> 8.35% (-0.82%) | 81.1% -> 81.1% | 1144 -> 870 (-274) | 40 -> 40 | 35 -> 41 | 67 -> 73 | 1.14 -> 0.98 |
| GreedyTurtle | 2 | 1.5% -> 1.6% (+0.0%) | 0.77% -> 0.79% (+0.02%) | 41.8% -> 44.9% | 605 -> 687 (+82) | 18 -> 16 | 12 -> 11 | 44 -> 43 | 1.50 -> 1.45 |

## 2. Pacing, Ring Activity & Mechanical Diagnostics

| Metric | Iter 8 | Iter 9 | Delta |
| :--- | ---: | ---: | ---: |
| wall_sec | 58.26 s | 54.24 s | -4.02 s |
| pacing_lv2_med / p90 | 111s / 275s | 109s / 259s | -2s / -16s |
| pacing_lv3_med / p90 | 202s / 418s | 195s / 384s | -7s / -34s |
| pacing_hive_med | 121s | 104s | -17s |
| lv1_lifetime_med | 117s | 129s | +12s |
| PvP HQ kills/min (R1 / R2 / R3) | 0.07 / 0.06 / 0.95 | 0.10 / 0.07 / 0.88 | +0.03 / +0.01 / -0.07 |
| PvP Unit kills/min (R1 / R2 / R3) | 31.1 / 56.6 / 1123.7 | 28.7 / 53.8 / 1128.2 | -2.4 / -2.8 / +4.5 |
| Avg drones alive (R1 / R2 / R3) | 24.0 / 39.4 / 393.5 | 23.5 / 38.8 / 374.9 | -0.5 / -0.6 / -18.6 |
| HQ Death Causes (Drones / TurretDrop / Combined) | 54.6% / 19.6% / 25.8% | 48.2% / 23.5% / 28.2% | -6.4% / +3.9% / +2.4% |
| turret_starvation_pct | 2.38% | 3.15% | +0.77% |
| avg_nodes_per_lv3_base | 1.14 | 1.07 | -0.07 |
| cross_ring_kills | 5 | 9 | +4 |
| pressure_field_drone_deaths | 6074 | 5820 | -254 |
| pressure_deaths_by_src (garrison / combat / reinforce) | 2794 / 3055 / 225 | 2628 / 2998 / 194 | -166 / -57 / -31 |
| pressure_deaths_by_profile (border_bully / other) | 542 / 5532 | 494 / 5326 | -48 / -206 |
| hive_intercept_kills | 8133 | 8197 | +64 |
| bfs_cascade_loss_pct | 4.60% | 4.76% | +0.16% |
| repair_uses | 2660 | 2736 | +76 |
| repair_save_rate_pct | 5.8% | 5.7% | -0.1% |
| repair_energy_share_pct | 2.63% | 2.77% | +0.14% |
| tp_attack_count | 686 | 707 | +21 |
| tp_escape_count | 1361 | 1400 | +39 |
| escape_tp_success_pct | 72.9% | 74.6% | +1.7% |
| escape_tp_lv3_success_pct | 69.1% | 73.0% | +3.9% |
| score_share_by_source (drones / modules / hq / pve) | 15.2% / 61.7% / 12.2% / 10.9% | 26.0% / 31.8% / 24.3% / 17.9% | +10.8% / -29.9% / +12.1% / +7.0% |

## 3. Kill Matrix (Iter 9, rows = killer, cols = victim)

| Killer \ Victim | Turret | Swarm | Tempo | Border | Oppor | NodeS | Greedy |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TurretDropper | 1 | 11 | 4 | 8 | 1 | 4 | 3 |
| SwarmSiege | 6 | 10 | 16 | 11 | 14 | 13 | 3 |
| TempoHybrid | 4 | 9 | 3 | 5 | 2 | 4 | 2 |
| BorderBully | 0 | 7 | 4 | 2 | 3 | 6 | 0 |
| Opportunist | 1 | 6 | 3 | 2 | 6 | 6 | 0 |
| NodeSniper | 4 | 16 | 9 | 2 | 6 | 2 | 1 |
| GreedyTurtle | 2 | 6 | 1 | 3 | 1 | 3 | 0 |
