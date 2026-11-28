# Stratio — Итерация 2: сырые данные 3 прогонов (`16 seeds × 15m`, `16 bots`, `seed 1000..1015`)

Исходные JSON-файлы:
- `sim_reports/iter2_baseline.json` — бейзлайн (`137b4d3`, `clearance = 120/100`)
- `sim_reports/iter2_step2_ai.json` — пункты 1–2 (развед-фабрика `TurretDropper`, безопасные полярные дуги, `EscapeTP`, `PointRepair`, `clearance = 120/100`)
- `sim_reports/iter2_step3_clearance40.json` — пункт 3 (то же + `teleport_zone_clearance = 40`, `teleport_node_clearance = 50`)

## 1. Сводка ключевых метрик

| Метрика | Baseline | Step 2 (AI/Arcs) | Step 3 (Clearance 40/50) |
| :--- | :---: | :---: | :---: |
| `Lv1->Lv2` med / p90 (s) | 108 / 267 | 105 / 217 | 101 / 213 |
| `Lv2->Lv3` med / p90 (s) | 205 / 464 | 210 / 391 | 195 / 387 |
| `Hive kill` med (s) | 163 | 173 | 128 |
| `Lv1 lifetime` med (s) | 97 | 101 | 106 |
| `PvP HQ kills/min` (R1 / R2 / R3) | 0.06 / 0.05 / 0.65 | 0.03 / 0.03 / 0.74 | 0.07 / 0.12 / 0.79 |
| `PvP Unit kills/min` (R1 / R2 / R3) | 63.7 / 295.3 / 1488.8 | 46.4 / 259.3 / 1986.0 | 51.0 / 263.5 / 1732.6 |
| `HQ Death Causes` (Drones / TurretDrop / Combined) | 89.7% / 6.0% / 4.3% | 86.4% / 5.8% / 7.9% | 71.2% / 11.4% / 17.4% |
| `turret_starvation_pct` | 0.08% | 0.02% | 0.12% |
| `cross_ring_kills` | 15 | 8 | 21 |
| `pressure_field_drone_deaths` | 124460 | 81186 | 105372 |
| `hive_intercept_kills` | 17674 | 11990 | 11557 |
| `bfs_cascade_loss_pct` | 8.86% | 8.36% | 7.63% |
| `repair_uses` | 22415 | 1939 | 2484 |
| `repair_save_rate_pct` | 0.2% | 3.9% | 3.2% |
| `repair_energy_share_pct` | 8.00% | 1.60% | 1.85% |
| `tp_attack_count` | 223 | 276 | 410 |
| `tp_escape_count` | 9 | 640 | 1018 |
| `escape_tp_success_pct` | 44.4% | 60.9% | 58.0% |
| `escape_tp_lv3_success_pct` | 44.4% | 58.0% | 49.4% |

## 2. Матрица архетипов (Top3% / MedScore / K / D / K:D)

| Профиль | Baseline | Step 2 (AI/Arcs) | Step 3 (Clearance 40/50) |
| :--- | :--- | :--- | :--- |
| **TurretDropper** | 1.1% / 673 / 2-2 (1.00) | 8.5% / 28964 / 8-10 (0.80) | 7.1% / 8067 / 16-19 (0.84) |
| **SwarmSiege** | 42.7% / 4191 / 66-69 (0.96) | 40.5% / 4537 / 68-59 (1.15) | 46.4% / 4055 / 85-69 (1.23) |
| **TempoHybrid** | 12.1% / 7175 / 26-30 (0.87) | 13.0% / 5946 / 19-31 (0.61) | 13.8% / 3982 / 38-37 (1.03) |
| **BorderBully** | 10.3% / 9241 / 24-18 (1.33) | 9.9% / 6058 / 32-26 (1.23) | 8.7% / 4627 / 21-33 (0.64) |
| **Opportunist** | 18.2% / 10502 / 29-20 (1.45) | 16.5% / 5767 / 25-30 (0.83) | 15.7% / 5753 / 25-32 (0.78) |
| **NodeSniper** | 10.4% / 4279 / 12-42 (0.29) | 8.3% / 4727 / 21-34 (0.62) | 8.3% / 4024 / 25-39 (0.64) |
| **GreedyTurtle** | 5.2% / 6097 / 15-3 (5.00) | 3.3% / 9273 / 13-1 (13.00) | 0.0% / 606 / 14-7 (2.00) |

## 3. Матрица убийств Step 3 (`rows = killer`, `cols = victim`)

| Killer \ Victim | Turre | Swarm | Tempo | Borde | Oppor | NodeS | Greed |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: |
| **TurretDropper** | 2 | 2 | 2 | 5 | 1 | 4 | 0 |
| **SwarmSiege** | 5 | 19 | 19 | 16 | 14 | 11 | 1 |
| **TempoHybrid** | 5 | 12 | 3 | 5 | 5 | 7 | 1 |
| **BorderBully** | 0 | 6 | 4 | 0 | 4 | 5 | 2 |
| **Opportunist** | 0 | 9 | 4 | 2 | 3 | 7 | 0 |
| **NodeSniper** | 1 | 14 | 4 | 1 | 4 | 1 | 0 |
| **GreedyTurtle** | 3 | 4 | 1 | 3 | 0 | 3 | 0 |
