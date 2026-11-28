# Stratio Simulation Comparison — Iteration 6

Параметры прогона: `16 seeds × 15m`, `16 bots`, `seed-start 1000`.
- **Iter 4:** `sim_reports/iter4.json`
- **Iter 5:** `sim_reports/iter5.json`
- **Iter 6:** `sim_reports/iter6.json` (сырой лог: `sim_reports/iter6_report.txt`)

## 1. Archetype Matrix (Iter 4 / Iter 5 / Iter 6)

| Profile | Slots | Top3% (I4 / I5 / I6) | Top3/Slot% (I4 / I5 / I6) | Combat% (I4 / I5 / I6) | MedScore (I4 / I5 / I6) | Kills (I4 / I5 / I6) | Deaths (I4 / I5 / I6) | Lives (I6) | K/D (I4 / I5 / I6) |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TurretDropper | 3 | 3.0% / 4.4% / 9.0% | 0.99% / 1.46% / 2.99% | 70.4% / 69.6% / 67.3% | 2086 / 2373 / 4869 | 18 / 23 / 53 | 13 / 33 / 20 | 68 | 1.38 / 0.70 / 2.65 |
| SwarmSiege | 3 | 47.2% / 58.7% / 39.6% | 15.72% / 19.56% / 13.19% | 81.7% / 81.5% / 81.0% | 1519 / 2695 / 1889 | 85 / 130 / 59 | 61 / 48 / 63 | 111 | 1.39 / 2.71 / 0.94 |
| TempoHybrid | 2 | 13.1% / 8.7% / 12.8% | 6.56% / 4.35% / 6.41% | 81.8% / 76.4% / 79.1% | 1597 / 1299 / 1354 | 31 / 17 / 20 | 37 / 49 / 41 | 73 | 0.84 / 0.35 / 0.49 |
| BorderBully | 2 | 2.2% / 1.0% / 7.6% | 1.08% / 0.48% / 3.79% | 79.7% / 77.3% / 76.4% | 1216 / 1293 / 1843 | 18 / 19 / 22 | 31 / 35 / 24 | 56 | 0.58 / 0.54 / 0.92 |
| Opportunist | 2 | 19.3% / 14.6% / 16.7% | 9.63% / 7.32% / 8.37% | 82.9% / 81.1% / 82.4% | 1402 / 1279 / 1660 | 36 / 35 / 21 | 40 / 41 / 34 | 66 | 0.90 / 0.85 / 0.62 |
| NodeSniper | 2 | 14.4% / 11.1% / 11.4% | 7.22% / 5.53% / 5.68% | 82.2% / 78.7% / 81.1% | 1455 / 1322 / 1415 | 22 / 16 / 21 | 42 / 52 / 37 | 69 | 0.52 / 0.31 / 0.57 |
| GreedyTurtle | 2 | 0.9% / 1.6% / 3.0% | 0.45% / 0.78% / 1.49% | 37.5% / 42.3% / 28.4% | 474 / 764 / 264 | 10 / 14 / 22 | 10 / 15 / 7 | 39 | 1.00 / 0.93 / 3.14 |

## 2. Pacing, Ring Activity & Mechanical Diagnostics

| Metric | Iter 4 | Iter 5 | Iter 6 | Delta (I6 - I4) |
| :--- | ---: | ---: | ---: | ---: |
| wall_sec | 70.64 s | 62.62 s | 43.07 s | -27.57 s |
| pacing_lv2_med / p90 | 109s / 238s | 112s / 269s | 110s / 268s | +1s / +30s |
| pacing_lv3_med / p90 | 180s / 398s | 206s / 418s | 195s / 401s | +15s / +3s |
| pacing_hive_med | 104s | 111s | 134s | +30s |
| lv1_lifetime_med | 117s | 99s | 116s | -1s |
| PvP HQ kills/min (R1 / R2 / R3) | 0.08 / 0.06 / 0.84 | 0.11 / 0.01 / 1.02 | 0.05 / 0.04 / 0.85 | -0.03 / -0.02 / +0.01 |
| PvP Unit kills/min (R1 / R2 / R3) | 29.9 / 57.0 / 1330.2 | 30.7 / 62.6 / 1130.3 | 29.7 / 50.5 / 1207.0 | -0.2 / -6.4 / -123.1 |
| Avg drones alive (R1 / R2 / R3) | 23.5 / 37.6 / 481.5 | 26.5 / 41.0 / 465.8 | 24.0 / 37.3 / 350.1 | +0.5 / -0.3 / -131.4 |
| HQ Death Causes (Drones / TurretDrop / Combined) | 66.7% / 14.1% / 19.2% | 63.7% / 15.4% / 20.9% | 39.4% / 37.6% / 23.0% | -27.3% / +23.5% / +3.8% |
| turret_starvation_pct | 0.08% | 0.07% | 0.25% | +0.17% |
| avg_nodes_per_lv3_base | 1.14 | 1.11 | 1.02 | -0.12 |
| cross_ring_kills | 5 | 4 | 3 | -2 |
| pressure_field_drone_deaths | 5826 | 6872 | 5434 | -392 |
| pressure_deaths_by_src (garrison / combat / reinforce) | 2817 / 2809 / 200 | 3150 / 3479 / 243 | 2615 / 2621 / 198 | -202 / -188 / -2 |
| pressure_deaths_by_profile (border_bully / other) | 424 / 5402 | 519 / 6353 | 660 / 4774 | +236 / -628 |
| hive_intercept_kills | 7368 | 7313 | 6601 | -767 |
| bfs_cascade_loss_pct | 4.47% | 4.86% | 3.94% | -0.53% |
| repair_uses | 2462 | 2481 | 2450 | -12 |
| repair_save_rate_pct | 5.4% | 4.6% | 5.2% | -0.2% |
| repair_energy_share_pct | 2.29% | 2.89% | 2.82% | +0.53% |
| tp_attack_count | 365 | 424 | 790 | +425 |
| tp_escape_count | 823 | 697 | 1364 | +541 |
| escape_tp_success_pct | 72.7% | 79.2% | 76.1% | +3.4% |
| escape_tp_lv3_success_pct | 68.8% | 77.3% | 74.7% | +5.9% |

## 3. Kill Matrix (Iter 6, rows = killer, cols = victim)

| Killer \ Victim | Turret | Swarm | Tempo | Border | Oppor | NodeS | Greedy |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TurretDropper | 9 | 14 | 9 | 5 | 7 | 6 | 3 |
| SwarmSiege | 4 | 14 | 10 | 8 | 9 | 14 | 0 |
| TempoHybrid | 1 | 7 | 4 | 3 | 5 | 0 | 0 |
| BorderBully | 0 | 8 | 4 | 1 | 2 | 6 | 1 |
| Opportunist | 1 | 6 | 4 | 3 | 4 | 3 | 0 |
| NodeSniper | 0 | 11 | 4 | 0 | 3 | 2 | 1 |
| GreedyTurtle | 2 | 3 | 6 | 2 | 4 | 3 | 2 |
