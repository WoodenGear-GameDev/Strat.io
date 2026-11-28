# Stratio Simulation Comparison — Iteration 11

Параметры прогона: `16 seeds × 15m`, `16 bots`, `seed-start 1000`.
- **Baseline:** `sim_reports/iter10.json`
- **Iter 11:** `sim_reports/iter11.json` (сырой лог: `sim_reports/iter11_report.txt`)

## 1. Archetype Matrix

| Profile | Slots | Top3% (Iter10 -> Iter11) | Top3/Slot% (Iter10 -> Iter11) | Combat% (Iter10 -> Iter11) | MedScore (Iter10 -> Iter11) | Kills (Iter10 -> Iter11) | Deaths (Iter10 -> Iter11) | Lives (Iter11) | K/D (Iter10 -> Iter11) | Avg Eng (I10 -> I11) | Avg Spd (I10 -> I11) |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TurretDropper | 3 | 11.0% -> 8.2% (-2.8%) | 3.68% -> 2.75% (-0.93%) | 69.2% -> 70.5% | 534 -> 505 (-29) | 83 -> 66 | 77 -> 87 | 135 | 1.08 -> 0.76 | 1.30 -> 1.22 | 33.5 -> 50.3 |
| SwarmSiege | 3 | 23.1% -> 28.5% (+5.4%) | 7.69% -> 9.51% (+1.81%) | 65.5% -> 67.9% | 816 -> 989 (+173) | 124 -> 151 | 177 -> 144 | 192 | 0.70 -> 1.05 | 0.00 -> 0.00 | 0.0 -> 0.0 |
| TempoHybrid | 2 | 12.9% -> 17.4% (+4.5%) | 6.45% -> 8.70% (+2.25%) | 66.7% -> 69.1% | 804 -> 655 (-149) | 66 -> 87 | 96 -> 83 | 115 | 0.69 -> 1.05 | 0.83 -> 0.92 | 21.0 -> 31.7 |
| BorderBully | 2 | 9.1% -> 5.9% (-3.1%) | 4.53% -> 2.97% (-1.56%) | 66.4% -> 64.3% | 564 -> 628 (+64) | 70 -> 53 | 83 -> 82 | 114 | 0.84 -> 0.65 | 0.49 -> 0.48 | 15.4 -> 22.3 |
| Opportunist | 2 | 12.8% -> 12.2% (-0.6%) | 6.40% -> 6.12% (-0.28%) | 70.0% -> 69.9% | 846 -> 742 (-104) | 80 -> 67 | 87 -> 87 | 119 | 0.92 -> 0.77 | 0.55 -> 0.57 | 16.7 -> 25.1 |
| NodeSniper | 2 | 25.2% -> 20.0% (-5.3%) | 12.62% -> 9.99% (-2.63%) | 70.5% -> 71.6% | 1222 -> 1394 (+172) | 124 -> 97 | 68 -> 73 | 105 | 1.82 -> 1.33 | 0.00 -> 0.00 | 0.0 -> 0.0 |
| GreedyTurtle | 2 | 5.9% -> 7.7% (+1.8%) | 2.94% -> 3.84% (+0.90%) | 59.1% -> 59.9% | 606 -> 935 (+329) | 44 -> 51 | 34 -> 32 | 64 | 1.29 -> 1.59 | 0.00 -> 0.00 | 0.0 -> 0.0 |

## 2. Pacing, Ring Activity & Mechanical Diagnostics

| Metric | Iter 10 | Iter 11 | Delta |
| :--- | ---: | ---: | ---: |
| wall_sec | 48.01 s | 52.30 s | +4.29 s |
| pacing_lv2_med / p90 | 92s / 165s | 95s / 182s | +3s / +17s |
| pacing_lv3_med / p90 | 157s / 288s | 157s / 284s | +0s / -4s |
| pacing_hive_med | 89s | 92s | +3s |
| lv1_lifetime_med | 87s | 98s | +11s |
| PvP HQ kills/min (R1 / R2 / R3) | 0.29 / 0.44 / 1.86 | 0.15 / 0.35 / 1.95 | -0.14 / -0.09 / +0.09 |
| PvP Unit kills/min (R1 / R2 / R3) | 25.5 / 61.0 / 496.6 | 21.1 / 49.5 / 535.3 | -4.4 / -11.5 / +38.7 |
| Avg drones alive (R1 / R2 / R3) | 28.1 / 52.0 / 286.2 | 25.1 / 47.6 / 316.2 | -3.0 / -4.4 / +30.0 |
| HQ Death Causes (Drones / TurretDrop / Combined) | 69.5% / 14.1% / 16.4% | 67.5% / 13.4% / 19.0% | -2.0% / -0.7% / +2.6% |
| turret_starvation_pct | 0.29% | 0.11% | -0.18% |
| avg_nodes_per_lv3_base | 1.34 | 1.34 | +0.00 |
| cross_ring_kills | 56 | 53 | -3 |
| pressure_field_drone_deaths | 13192 | 4710 | -8482 |
| pressure_deaths_by_src (garrison / combat / reinforce) | 5243 / 7121 / 828 | 235 / 3606 / 869 | -5008 / -3515 / +41 |
| pressure_deaths_by_profile (border_bully / other) | 1284 / 11908 | 1057 / 3653 | -227 / -8255 |
| hive_intercept_kills | 5289 | 4771 | -518 |
| bfs_cascade_loss_pct | 7.93% | 7.92% | -0.01% |
| repair_uses | 4308 | 4095 | -213 |
| repair_save_rate_pct | 3.0% | 3.7% | +0.7% |
| repair_energy_share_pct | 3.95% | 4.12% | +0.17% |
| tp_attack_count | 701 | 593 | -108 |
| tp_escape_count | 2022 | 2148 | +126 |
| escape_tp_success_pct | 48.7% | 46.1% | -2.6% |
| escape_tp_lv3_success_pct | 36.8% | 33.6% | -3.2% |
| score_share_by_source (drones / modules / hq / pve) | 6.3% / 46.3% / 30.3% / 17.1% | 6.6% / 48.1% / 29.2% / 16.1% | +0.3% / +1.8% / -1.1% / -1.0% |
| factories_destroyed_per_min | 29.45 | 29.60 | +0.15 |
| engines_destroyed_per_min | 5.96 | 5.29 | -0.67 |
| los_redirected_shots_pct | 25.3% | 27.7% | +2.4% |

## 3. Kill Matrix (Iter 11, rows = killer, cols = victim)

| Killer \ Victim | Turret | Swarm | Tempo | Border | Oppor | NodeS | Greedy |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TurretDropper | 14 | 5 | 14 | 14 | 9 | 8 | 2 |
| SwarmSiege | 23 | 28 | 24 | 14 | 24 | 26 | 12 |
| TempoHybrid | 13 | 28 | 6 | 9 | 16 | 12 | 3 |
| BorderBully | 1 | 15 | 4 | 10 | 12 | 8 | 3 |
| Opportunist | 8 | 17 | 14 | 9 | 7 | 9 | 3 |
| NodeSniper | 10 | 38 | 12 | 15 | 12 | 4 | 6 |
| GreedyTurtle | 15 | 9 | 7 | 9 | 6 | 4 | 1 |
