# Stratio Simulation Comparison — Iteration 7

Параметры прогона: `16 seeds × 15m`, `16 bots`, `seed-start 1000`.
- **Baseline:** `sim_reports/iter6.json`
- **Iter 7:** `sim_reports/iter7.json` (сырой лог: `sim_reports/iter7_report.txt`)

## 1. Archetype Matrix

| Profile | Slots | Top3% (Iter6 -> Iter7) | Top3/Slot% (Iter6 -> Iter7) | Combat% (Iter6 -> Iter7) | MedScore (Iter6 -> Iter7) | Kills (Iter6 -> Iter7) | Deaths (Iter6 -> Iter7) | Lives (Iter6 -> Iter7) | K/D (Iter6 -> Iter7) |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TurretDropper | 3 | 9.0% -> 5.7% (-3.3%) | 2.99% -> 1.89% (-1.10%) | 67.3% -> 66.7% | 4869 -> 2575 (-2294) | 53 -> 47 | 20 -> 26 | 68 -> 74 | 2.65 -> 1.81 |
| SwarmSiege | 3 | 39.6% -> 40.4% (+0.8%) | 13.19% -> 13.46% (+0.28%) | 81.0% -> 80.6% | 1889 -> 1866 (-23) | 59 -> 62 | 63 -> 65 | 111 -> 113 | 0.94 -> 0.95 |
| TempoHybrid | 2 | 12.8% -> 12.2% (-0.7%) | 6.41% -> 6.08% (-0.33%) | 79.1% -> 80.7% | 1354 -> 1472 (+118) | 20 -> 24 | 41 -> 33 | 73 -> 65 | 0.49 -> 0.73 |
| BorderBully | 2 | 7.6% -> 1.9% (-5.7%) | 3.79% -> 0.94% (-2.86%) | 76.4% -> 76.7% | 1843 -> 1884 (+41) | 22 -> 16 | 24 -> 30 | 56 -> 62 | 0.92 -> 0.53 |
| Opportunist | 2 | 16.7% -> 17.0% (+0.3%) | 8.37% -> 8.52% (+0.15%) | 82.4% -> 82.1% | 1660 -> 1643 (-17) | 21 -> 21 | 34 -> 35 | 66 -> 67 | 0.62 -> 0.60 |
| NodeSniper | 2 | 11.4% -> 17.0% (+5.7%) | 5.68% -> 8.52% (+2.84%) | 81.1% -> 83.1% | 1415 -> 1966 (+551) | 21 -> 26 | 37 -> 38 | 69 -> 70 | 0.57 -> 0.68 |
| GreedyTurtle | 2 | 3.0% -> 5.8% (+2.9%) | 1.49% -> 2.91% (+1.43%) | 28.4% -> 41.3% | 264 -> 1850 (+1586) | 22 -> 26 | 7 -> 4 | 39 -> 36 | 3.14 -> 6.50 |

## 2. Pacing, Ring Activity & Mechanical Diagnostics

| Metric | Iter 6 | Iter 7 | Delta |
| :--- | ---: | ---: | ---: |
| wall_sec | 43.07 s | 43.94 s | +0.87 s |
| pacing_lv2_med / p90 | 110s / 268s | 106s / 274s | -4s / +6s |
| pacing_lv3_med / p90 | 195s / 401s | 190s / 430s | -5s / +29s |
| pacing_hive_med | 134s | 116s | -18s |
| lv1_lifetime_med | 116s | 124s | +8s |
| PvP HQ kills/min (R1 / R2 / R3) | 0.05 / 0.04 / 0.85 | 0.07 / 0.02 / 0.87 | +0.02 / -0.02 / +0.02 |
| PvP Unit kills/min (R1 / R2 / R3) | 29.7 / 50.5 / 1207.0 | 29.2 / 58.4 / 1249.2 | -0.5 / +7.9 / +42.2 |
| Avg drones alive (R1 / R2 / R3) | 24.0 / 37.3 / 350.1 | 22.9 / 39.8 / 367.5 | -1.1 / +2.5 / +17.4 |
| HQ Death Causes (Drones / TurretDrop / Combined) | 39.4% / 37.6% / 23.0% | 45.9% / 33.8% / 20.3% | +6.5% / -3.8% / -2.7% |
| turret_starvation_pct | 0.25% | 0.11% | -0.14% |
| avg_nodes_per_lv3_base | 1.02 | 1.13 | +0.11 |
| cross_ring_kills | 3 | 2 | -1 |
| pressure_field_drone_deaths | 5434 | 5558 | +124 |
| pressure_deaths_by_src (garrison / combat / reinforce) | 2615 / 2621 / 198 | 2590 / 2747 / 221 | -25 / +126 / +23 |
| pressure_deaths_by_profile (border_bully / other) | 660 / 4774 | 385 / 5173 | -275 / +399 |
| hive_intercept_kills | 6601 | 7166 | +565 |
| bfs_cascade_loss_pct | 3.94% | 3.17% | -0.77% |
| repair_uses | 2450 | 2693 | +243 |
| repair_save_rate_pct | 5.2% | 5.7% | +0.5% |
| repair_energy_share_pct | 2.82% | 2.97% | +0.15% |
| tp_attack_count | 790 | 661 | -129 |
| tp_escape_count | 1364 | 1230 | -134 |
| escape_tp_success_pct | 76.1% | 77.2% | +1.1% |
| escape_tp_lv3_success_pct | 74.7% | 75.1% | +0.4% |

## 3. Kill Matrix (Iter 7, rows = killer, cols = victim)

| Killer \ Victim | Turret | Swarm | Tempo | Border | Oppor | NodeS | Greedy |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TurretDropper | 9 | 9 | 7 | 8 | 6 | 6 | 2 |
| SwarmSiege | 4 | 19 | 7 | 9 | 11 | 12 | 0 |
| TempoHybrid | 3 | 8 | 3 | 2 | 5 | 3 | 0 |
| BorderBully | 0 | 3 | 2 | 1 | 3 | 7 | 0 |
| Opportunist | 0 | 7 | 3 | 1 | 6 | 4 | 0 |
| NodeSniper | 4 | 11 | 3 | 2 | 2 | 4 | 0 |
| GreedyTurtle | 2 | 8 | 7 | 5 | 1 | 2 | 1 |
