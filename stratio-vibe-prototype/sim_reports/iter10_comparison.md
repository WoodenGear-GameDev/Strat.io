# Stratio Simulation Comparison — Iteration 10

Параметры прогона: `16 seeds × 15m`, `16 bots`, `seed-start 1000`.
- **Baseline:** `sim_reports/iter9.json`
- **Iter 10:** `sim_reports/iter10.json` (сырой лог: `sim_reports/iter10_report.txt`)

## 1. Archetype Matrix

| Profile | Slots | Top3% (Iter9 -> Iter10) | Top3/Slot% (Iter9 -> Iter10) | Combat% (Iter9 -> Iter10) | MedScore (Iter9 -> Iter10) | Kills (Iter9 -> Iter10) | Deaths (Iter9 -> Iter10) | Lives (Iter10) | K/D (Iter9 -> Iter10) | Avg Eng | Avg Spd |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TurretDropper | 3 | 5.0% -> 11.0% (+6.1%) | 1.65% -> 3.68% (+2.03%) | 66.1% -> 69.2% | 922 -> 534 (-388) | 32 -> 83 | 25 -> 77 | 125 | 1.28 -> 1.08 | 1.30 | 33.5 |
| SwarmSiege | 3 | 38.9% -> 23.1% (-15.9%) | 12.98% -> 7.69% (-5.28%) | 79.5% -> 65.5% | 905 -> 816 (-89) | 73 -> 124 | 65 -> 177 | 225 | 1.12 -> 0.70 | 0.00 | 0.0 |
| TempoHybrid | 2 | 10.6% -> 12.9% (+2.3%) | 5.29% -> 6.45% (+1.16%) | 77.9% -> 66.7% | 736 -> 804 (+68) | 29 -> 66 | 42 -> 96 | 128 | 0.69 -> 0.69 | 0.83 | 21.0 |
| BorderBully | 2 | 6.6% -> 9.1% (+2.5%) | 3.30% -> 4.53% (+1.23%) | 74.7% -> 66.4% | 510 -> 564 (+54) | 22 -> 70 | 34 -> 83 | 115 | 0.65 -> 0.84 | 0.49 | 15.4 |
| Opportunist | 2 | 20.6% -> 12.8% (-7.9%) | 10.32% -> 6.40% (-3.93%) | 81.6% -> 70.0% | 761 -> 846 (+85) | 24 -> 80 | 37 -> 87 | 119 | 0.65 -> 0.92 | 0.55 | 16.7 |
| NodeSniper | 2 | 16.7% -> 25.2% (+8.5%) | 8.35% -> 12.62% (+4.27%) | 81.1% -> 70.5% | 870 -> 1222 (+352) | 40 -> 124 | 41 -> 68 | 100 | 0.98 -> 1.82 | 0.00 | 0.0 |
| GreedyTurtle | 2 | 1.6% -> 5.9% (+4.3%) | 0.79% -> 2.94% (+2.15%) | 44.9% -> 59.1% | 687 -> 606 (-81) | 16 -> 44 | 11 -> 34 | 66 | 1.45 -> 1.29 | 0.00 | 0.0 |

## 2. Pacing, Ring Activity & Mechanical Diagnostics

| Metric | Iter 9 | Iter 10 | Delta |
| :--- | ---: | ---: | ---: |
| wall_sec | 54.24 s | 48.01 s | -6.23 s |
| pacing_lv2_med / p90 | 109s / 259s | 92s / 165s | -17s / -94s |
| pacing_lv3_med / p90 | 195s / 384s | 157s / 288s | -38s / -96s |
| pacing_hive_med | 104s | 89s | -15s |
| lv1_lifetime_med | 129s | 87s | -42s |
| PvP HQ kills/min (R1 / R2 / R3) | 0.10 / 0.07 / 0.88 | 0.29 / 0.44 / 1.86 | +0.19 / +0.37 / +0.98 |
| PvP Unit kills/min (R1 / R2 / R3) | 28.7 / 53.8 / 1128.2 | 25.5 / 61.0 / 496.6 | -3.2 / +7.2 / -631.5 |
| Avg drones alive (R1 / R2 / R3) | 23.5 / 38.8 / 374.9 | 28.1 / 52.0 / 286.2 | +4.6 / +13.2 / -88.7 |
| HQ Death Causes (Drones / TurretDrop / Combined) | 48.2% / 23.5% / 28.2% | 69.5% / 14.1% / 16.4% | +21.3% / -9.4% / -11.8% |
| turret_starvation_pct | 3.15% | 0.29% | -2.86% |
| avg_nodes_per_lv3_base | 1.07 | 1.34 | +0.27 |
| cross_ring_kills | 9 | 56 | +47 |
| pressure_field_drone_deaths | 5820 | 13192 | +7372 |
| pressure_deaths_by_src (garrison / combat / reinforce) | 2628 / 2998 / 194 | 5243 / 7121 / 828 | +2615 / +4123 / +634 |
| pressure_deaths_by_profile (border_bully / other) | 494 / 5326 | 1284 / 11908 | +790 / +6582 |
| hive_intercept_kills | 8197 | 5289 | -2908 |
| bfs_cascade_loss_pct | 4.76% | 7.93% | +3.17% |
| repair_uses | 2736 | 4308 | +1572 |
| repair_save_rate_pct | 5.7% | 3.0% | -2.7% |
| repair_energy_share_pct | 2.77% | 3.95% | +1.18% |
| tp_attack_count | 707 | 701 | -6 |
| tp_escape_count | 1400 | 2022 | +622 |
| escape_tp_success_pct | 74.6% | 48.7% | -25.9% |
| escape_tp_lv3_success_pct | 73.0% | 36.8% | -36.2% |
| score_share_by_source (drones / modules / hq / pve) | 26.0% / 31.8% / 24.3% / 17.9% | 6.3% / 46.3% / 30.3% / 17.1% | -19.7% / +14.5% / +6.0% / -0.8% |
| factories_destroyed_per_min | — | 29.45 | — |
| engines_destroyed_per_min | — | 5.96 | — |
| los_redirected_shots_pct | — | 25.3% | — |

## 3. Kill Matrix (Iter 10, rows = killer, cols = victim)

| Killer \ Victim | Turret | Swarm | Tempo | Border | Oppor | NodeS | Greedy |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TurretDropper | 13 | 18 | 13 | 22 | 13 | 3 | 1 |
| SwarmSiege | 16 | 26 | 19 | 13 | 21 | 19 | 10 |
| TempoHybrid | 10 | 23 | 4 | 6 | 7 | 11 | 5 |
| BorderBully | 4 | 18 | 17 | 5 | 13 | 10 | 3 |
| Opportunist | 8 | 34 | 7 | 10 | 7 | 10 | 4 |
| NodeSniper | 11 | 45 | 18 | 15 | 15 | 11 | 9 |
| GreedyTurtle | 8 | 12 | 10 | 5 | 7 | 2 | 0 |
