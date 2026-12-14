import { getBuildingConfigByKind, getBuildingRadius } from "../balance.ts";
import {
  findLocalRhombusVerts,
  isLargeBuilding,
  type ClientGameState,
  type VisionCircle,
} from "../state/index.ts";
import {
  drawBar,
  drawHexPolygon,
  drawPolygon,
  drawRhombusPoly,
  isCircleInVision,
  isPointInVision,
  type ZonePosition,
} from "./primitives.ts";

function drawArcProgress(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  arcR: number,
  color: string,
  ratio: number,
): void {
  ctx.save();
  ctx.strokeStyle = "rgba(14, 16, 20, 0.65)";
  ctx.lineWidth = 3.4;
  ctx.beginPath();
  ctx.arc(x, y, arcR, 0, Math.PI * 2);
  ctx.stroke();

  ctx.strokeStyle = color;
  ctx.lineWidth = 2.6;
  ctx.beginPath();
  ctx.arc(x, y, arcR, -Math.PI / 2, -Math.PI / 2 + Math.PI * 2 * ratio);
  ctx.stroke();
  ctx.restore();
}

export function drawBuildings(
  ctx: CanvasRenderingContext2D,
  state: ClientGameState,
  zonePositions: Map<number, ZonePosition>,
  now: number,
  visionCircles: VisionCircle[],
): void {
  for (const b of state.buildings.values()) {
    const zone = zonePositions.get(b.ownerId);
    if (!zone) continue;

    const isOwn = b.ownerId === state.playerId;
    if (isOwn && b.hp > 0 && state.isBuildingPendingSold(b.id)) {
      continue;
    }
    const isHive = state.isHivePlayer(b.ownerId);
    const radius = getBuildingRadius(state.balance, b.kind);
    if (!isOwn && !isCircleInVision(zone.x + b.relX, zone.y + b.relY, radius, visionCircles)) {
      continue;
    }

    const hit = state.buildingHitEffects.get(b.id);
    const hitT =
      hit && now < hit.untilMs
        ? Math.max(0, (hit.untilMs - now) / Math.max(1, hit.untilMs - hit.startMs))
        : 0;
    const shakeAmp = hitT * 3.5;
    const shakeX = hitT > 0 ? Math.sin(now * 0.14 + b.id) * shakeAmp : 0;
    const shakeY = hitT > 0 ? Math.cos(now * 0.17 + b.id) * shakeAmp : 0;

    const zx = zone.x + shakeX;
    const zy = zone.y + shakeY;
    const x = zx + b.relX;
    const y = zy + b.relY;
    const cfg = getBuildingConfigByKind(state.balance, b.kind);
    const rhVerts = !isLargeBuilding(b.kind) ? findLocalRhombusVerts(b.relX, b.relY) : null;

    if (b.hp <= 0) {
      const ruinSec = Math.max(0.5, state.balance.world.ruin_block_sec ?? 3.0);
      const remRuinSec = Math.max(0, b.meta * 0.1 - state.snapElapsedSec);
      const ruinRatio = Math.max(0, Math.min(1, remRuinSec / ruinSec));
      const fade = 0.78 + 0.22 * ruinRatio;
      const pulse = 0.72 + 0.28 * Math.sin(now * 0.012 + b.id);
      const seed = (b.id * 2654435761) >>> 0;
      const baseAngle = ((seed % 360) * Math.PI) / 180;
      const scorchedFill = `rgba(54, 58, 68, ${(0.92 * fade).toFixed(2)})`;
      const scorchedStroke = isOwn
        ? `rgba(255, 152, 82, ${(0.92 * fade).toFixed(2)})`
        : `rgba(224, 122, 98, ${(0.85 * fade).toFixed(2)})`;
      const debrisFill = isOwn
        ? `rgba(92, 126, 176, ${(0.90 * fade).toFixed(2)})`
        : isHive
          ? `rgba(64, 138, 98, ${(0.90 * fade).toFixed(2)})`
          : `rgba(176, 86, 94, ${(0.90 * fade).toFixed(2)})`;
      const chipStroke = `rgba(226, 232, 240, ${(0.55 * fade).toFixed(2)})`;

      ctx.save();
      if (isLargeBuilding(b.kind) || !rhVerts) {
        drawHexPolygon(ctx, x, y, 29, scorchedFill, undefined, 0);
        ctx.setLineDash([6, 4]);
        drawHexPolygon(ctx, x, y, 29, undefined, scorchedStroke, 2.2);
        ctx.setLineDash([]);

        // Shattered hull fragments with bright chipped edges
        for (let i = 0; i < 4; i++) {
          const a = baseAngle + i * 1.55 + ((seed >> (i * 3)) & 3) * 0.14;
          const dist = 10 + ((seed >> (i * 5)) & 6);
          const fx = x + Math.cos(a) * dist;
          const fy = y + Math.sin(a) * dist;
          ctx.fillStyle = debrisFill;
          ctx.strokeStyle = chipStroke;
          ctx.lineWidth = 1.4;
          drawPolygon(ctx, fx, fy, 7.5 + (i % 2) * 2.5, 4);
        }

        // Glowing hot fracture lines radiating from crater
        ctx.strokeStyle = `rgba(255, 140, 66, ${(0.85 * fade * pulse).toFixed(2)})`;
        ctx.lineWidth = 2.0;
        ctx.beginPath();
        for (let i = 0; i < 5; i++) {
          const a = baseAngle + i * 1.25;
          const len = 15 + ((seed >> (i * 2)) & 7);
          ctx.moveTo(x, y);
          ctx.lineTo(x + Math.cos(a) * (len * 0.55), y + Math.sin(a) * (len * 0.55));
          ctx.lineTo(x + Math.cos(a + 0.18) * len, y + Math.sin(a + 0.18) * len);
        }
        ctx.stroke();
      } else {
        drawRhombusPoly(ctx, zx, zy, b.relX, b.relY, rhVerts, 0.88, scorchedFill, undefined, 0);
        ctx.setLineDash([5, 3]);
        drawRhombusPoly(ctx, zx, zy, b.relX, b.relY, rhVerts, 0.88, undefined, scorchedStroke, 2.0);
        ctx.setLineDash([]);
        ctx.fillStyle = debrisFill;
        ctx.strokeStyle = chipStroke;
        ctx.lineWidth = 1.3;
        drawPolygon(ctx, x - 4.5, y + 2, 5.8, 4);
        drawPolygon(ctx, x + 5.5, y - 3, 5.2, 3);
      }

      // Bright smoldering ember core
      const emberR = (isLargeBuilding(b.kind) ? 14 : 9) * (0.55 + 0.45 * ruinRatio);
      const grad = ctx.createRadialGradient(x, y, 0, x, y, Math.max(3, emberR));
      grad.addColorStop(0, `rgba(255, 224, 130, ${(0.92 * pulse).toFixed(2)})`);
      grad.addColorStop(0.45, `rgba(255, 118, 52, ${(0.68 * pulse).toFixed(2)})`);
      grad.addColorStop(1, "rgba(220, 62, 40, 0)");
      ctx.fillStyle = grad;
      ctx.beginPath();
      ctx.arc(x, y, Math.max(3, emberR), 0, Math.PI * 2);
      ctx.fill();

      // Clear build-lock countdown ring on own ruins
      if (isOwn && ruinRatio > 0) {
        drawArcProgress(ctx, x, y, isLargeBuilding(b.kind) ? 21 : 12.5, "#ff9f43", ruinRatio);
      }
      ctx.restore();
      continue;
    }

    const effLevel = isOwn ? Math.min(3, b.level + state.getPendingUpgradeLevel(b.id)) : b.level;
    const effMeta = isOwn ? (state.getPendingConfigMeta(b.id) ?? b.meta) : b.meta;
    const effRepairPending = isOwn && b.repairDs === 0 && state.hasPendingRepair(b.id);

    if (state.interaction.kind === "building_card" && b.id === state.interaction.buildingId) {
      let range = cfg?.levels[effLevel - 1]?.range ?? 0;
      if (b.kind === 2 && cfg?.modes) {
        const tMode = effMeta & 0x03;
        const mCfg = cfg.modes.find((m) => m.mode_id === tMode) ?? cfg.modes[0];
        if (mCfg && effLevel >= mCfg.min_level) {
          const idx = Math.max(0, effLevel - mCfg.min_level);
          range = mCfg.levels[Math.min(idx, mCfg.levels.length - 1)]?.range ?? range;
        }
      }
      if (range > 0) {
        ctx.strokeStyle = "rgba(232, 197, 132, 0.30)";
        ctx.setLineDash([6, 6]);
        ctx.beginPath();
        ctx.arc(x, y, range, 0, Math.PI * 2);
        ctx.stroke();
        ctx.setLineDash([]);
      }
    }

    // Layer 1: Base hull background (синий фон)
    const baseFill =
      b.kind === 0
        ? isOwn
          ? "#2fa39a"
          : isHive
            ? "#1e8f55"
            : "#df4d6a"
        : b.kind === 5
          ? isOwn
            ? "#3f8ca8"
            : isHive
              ? "#22784a"
              : "#d4556b"
          : b.kind === 6
          ? isOwn
            ? "#4f6d9a"
            : isHive
              ? "#2e8b57"
              : "#a65545"
          : isOwn
            ? "#4a78c2"
            : isHive
              ? "#2e8b57"
              : "#c95b62";

    ctx.fillStyle = baseFill;
    ctx.strokeStyle = "#0e1013";
    ctx.lineWidth = 2;

    if (b.kind === 1) {
      if (rhVerts) {
        drawRhombusPoly(ctx, zx, zy, b.relX, b.relY, rhVerts, 0.88, baseFill, "#0e1013", 2);
      } else {
        drawPolygon(ctx, x, y, 18.5, 6);
      }
    } else if (b.kind === 0 || b.kind === 2 || b.kind === 3 || b.kind === 5 || b.kind === 6) {
      drawPolygon(ctx, x, y, 30, 6);
    } else {
      ctx.beginPath();
      ctx.arc(x, y, radius, 0, Math.PI * 2);
      ctx.fill();
      ctx.stroke();
    }

    // Layer 2: Upgrade level rings (метки прокачки — строго поверх фона, под оформлением)
    if (effLevel > 1) {
      if (isLargeBuilding(b.kind) || !rhVerts) {
        for (let l = 1; l < effLevel; l++) {
          drawHexPolygon(ctx, x, y, 30 - 5 * l, undefined, "#e8c584", 1.3);
        }
      } else {
        for (let l = 1; l < effLevel; l++) {
          drawRhombusPoly(
            ctx,
            zx,
            zy,
            b.relX,
            b.relY,
            rhVerts,
            0.88 - 0.18 * l,
            undefined,
            "#e8c584",
            1.3,
          );
        }
      }
    }

    // Layer 3: Building decorations & functional details (оформление)
    ctx.strokeStyle = "#0e1013";
    ctx.lineWidth = 2;
    switch (b.kind) {
      case 0: {
        // Ядро — центр в цвете света движков с пульсацией цветом (форма шестиугольника фиксирована)
        const pulse = 0.5 + 0.5 * Math.sin(now * 0.006);
        const lerp = (a: number, c: number) => Math.round(a + (c - a) * pulse);
        ctx.fillStyle = isOwn
          ? `rgb(${lerp(62, 154)}, ${lerp(158, 226)}, ${lerp(212, 255)})`
          : isHive
            ? `rgb(${lerp(60, 162)}, ${lerp(176, 248)}, ${lerp(108, 194)})`
            : `rgb(${lerp(204, 255)}, ${lerp(102, 186)}, ${lerp(118, 196)})`;
        drawPolygon(ctx, x, y, 10, 6);
        break;
      }
      case 1: // Генератор
        ctx.save();
        ctx.translate(x, y);
        ctx.rotate(now * 0.002);
        ctx.fillStyle = isHive ? "#bbf7d0" : "#e8c584";
        drawPolygon(ctx, 0, 0, 8.5, 4);
        ctx.restore();
        break;
      case 2: {
        // Турель (smooth shortest-arc angle interpolation to prevent stutter under packet loss)
        const targetRad = (b.angle / 255) * Math.PI * 2;
        const prevRad = state.turretRenderAngles.get(b.id);
        let rad = targetRad;
        if (prevRad !== undefined) {
          let diff = targetRad - prevRad;
          while (diff > Math.PI) diff -= Math.PI * 2;
          while (diff < -Math.PI) diff += Math.PI * 2;
          rad = prevRad + diff * 0.35;
        }
        state.turretRenderAngles.set(b.id, rad);
        const tMode = effMeta & 0x03;
        const reconfiguring = b.reconfigDs > 0;
        ctx.fillStyle = isOwn ? "#385b96" : isHive ? "#1b5e3a" : "#a6454c";
        ctx.beginPath();
        ctx.arc(x, y, 16, 0, Math.PI * 2);
        ctx.fill();
        ctx.stroke();

        ctx.save();
        ctx.translate(x, y);
        ctx.rotate(rad);
        if (reconfiguring) ctx.globalAlpha = 0.45;
        if (tMode === 1) {
          // Плазма / Мортира: широкий ствол с энергетическим ядром
          ctx.fillStyle = "#94a3b8";
          ctx.fillRect(2, -7.5, 22, 15);
          ctx.strokeRect(2, -7.5, 22, 15);
          ctx.fillStyle = isOwn ? "#38bdf8" : isHive ? "#4ade80" : "#fb7185";
          ctx.beginPath();
          ctx.arc(13, 0, 4.5, 0, Math.PI * 2);
          ctx.fill();
        } else if (tMode === 2) {
          // Осадная / Рейлган: длинный рельсовый ствол с направляющими
          ctx.fillStyle = "#cbd5e1";
          ctx.fillRect(2, -3.5, 34, 7);
          ctx.strokeRect(2, -3.5, 34, 7);
          ctx.fillStyle = isOwn ? "#60a5fa" : "#f87171";
          ctx.fillRect(6, -7.5, 21, 2.5);
          ctx.fillRect(6, 5.0, 21, 2.5);
        } else {
          // Автопушка: сдвоенный тонкий ствол
          ctx.fillStyle = "#c2c7cf";
          ctx.fillRect(3, -5.5, 25, 3.6);
          ctx.strokeRect(3, -5.5, 25, 3.6);
          ctx.fillRect(3, 1.9, 25, 3.6);
          ctx.strokeRect(3, 1.9, 25, 3.6);
        }
        ctx.restore();

        if (reconfiguring) {
          const frac = Math.min(1, b.reconfigDs / 35);
          ctx.save();
          ctx.strokeStyle = "#f59e0b";
          ctx.lineWidth = 3.2;
          ctx.beginPath();
          ctx.arc(x, y, 21, -Math.PI / 2, -Math.PI / 2 + Math.PI * 2 * frac);
          ctx.stroke();
          ctx.restore();
        }
        break;
      }
      case 3: {
        // Дроны
        const bayFill = isOwn ? "#284777" : isHive ? "#1b5e3a" : "#87373d";
        const hatchFill = isOwn ? "#101f38" : isHive ? "#0b2e1b" : "#421519";
        const hatchAccent = isOwn ? "#1f3860" : isHive ? "#14482c" : "#66242a";
        ctx.fillStyle = bayFill;
        drawPolygon(ctx, x, y, 16, 4);

        // Recessed launch hatch silhouette showing currently selected unit type
        const reqUnit = (effMeta >> 2) & 0x07;
        const unitType = reqUnit === 2 && effLevel >= 3 ? 2 : reqUnit === 1 && effLevel >= 2 ? 1 : 0;
        ctx.save();
        ctx.fillStyle = hatchFill;
        ctx.strokeStyle = "rgba(7, 10, 16, 0.85)";
        ctx.lineWidth = 1.2;
        ctx.lineJoin = "round";
        if (unitType === 2) {
          // Титан — тяжёлый гексагональный люк
          drawPolygon(ctx, x, y, 9.4, 6);
          ctx.strokeStyle = hatchAccent;
          ctx.lineWidth = 1.1;
          ctx.beginPath();
          for (let i = 0; i < 6; i++) {
            const a = (Math.PI / 3) * i;
            const px = x + Math.cos(a) * 4.8;
            const py = y + Math.sin(a) * 4.8;
            if (i === 0) ctx.moveTo(px, py);
            else ctx.lineTo(px, py);
          }
          ctx.closePath();
          ctx.stroke();
        } else if (unitType === 1) {
          // Стрелок — ромбовидный люк с сердцевиной
          drawPolygon(ctx, x, y, 9.6, 4);
          ctx.fillStyle = hatchAccent;
          ctx.strokeStyle = "rgba(7, 10, 16, 0.7)";
          ctx.lineWidth = 0.9;
          drawPolygon(ctx, x, y, 3.6, 4);
        } else {
          // Рейдер — вытянутый треугольный люк-истребитель
          ctx.beginPath();
          ctx.moveTo(x, y - 8.8);
          ctx.lineTo(x + 6.4, y + 6.2);
          ctx.lineTo(x, y + 3.4);
          ctx.lineTo(x - 6.4, y + 6.2);
          ctx.closePath();
          ctx.fill();
          ctx.stroke();
        }
        ctx.restore();

        if ((effMeta & 1) !== 0) {
          ctx.fillStyle = "rgba(18, 19, 22, 0.85)";
          ctx.beginPath();
          ctx.arc(x, y, 11, 0, Math.PI * 2);
          ctx.fill();
          ctx.fillStyle = "#e8c584";
          ctx.fillRect(x - 4.5, y - 5, 3, 10);
          ctx.fillRect(x + 1.5, y - 5, 3, 10);
        }
        break;
      }
      case 5: // Узел
        ctx.fillStyle = isOwn ? "#255b70" : isHive ? "#164d30" : "#8f3344";
        drawPolygon(ctx, x, y, 16, 6);
        ctx.fillStyle = isOwn ? "#a8c7fa" : isHive ? "#86efac" : "#f2b8b5";
        drawPolygon(ctx, x, y, 8, 3);
        break;
      case 6: // Движок
        ctx.fillStyle = isOwn ? "#263b5c" : isHive ? "#1b5e3a" : "#6e3229";
        ctx.beginPath();
        ctx.arc(x, y, 15, 0, Math.PI * 2);
        ctx.fill();
        ctx.stroke();
        ctx.fillStyle = isOwn ? "#7dd3fc" : isHive ? "#86efac" : "#fda4af";
        ctx.beginPath();
        ctx.arc(x, y, 7.5 + Math.sin(now * 0.01) * 1.4, 0, Math.PI * 2);
        ctx.fill();
        break;
      default:
        break;
    }

    if (hitT > 0) {
      const hitFill = `rgba(255, 220, 185, ${(0.52 * hitT).toFixed(2)})`;
      const hitStroke = `rgba(255, 110, 96, ${(0.92 * hitT).toFixed(2)})`;
      if (isLargeBuilding(b.kind) || !rhVerts) {
        drawHexPolygon(ctx, x, y, 30, hitFill, hitStroke, 2.5);
      } else {
        drawRhombusPoly(ctx, zx, zy, b.relX, b.relY, rhVerts, 0.88, hitFill, hitStroke, 2.2);
      }
    }

    if (b.repairDs > 0 || effRepairPending) {
      const totalSec = Math.max(b.repairDs, b.repairTotalDs, 1) * 0.1;
      const remSec = Math.max(0, b.repairDs * 0.1 - state.snapElapsedSec);
      const prog = effRepairPending ? 0.12 : Math.max(0, Math.min(1, 1 - remSec / totalSec));
      drawArcProgress(ctx, x, y, isLargeBuilding(b.kind) ? 21 : 12.5, "#81c995", prog);
    }
  }

  // Optimistic local ghost rendering for in-flight build commands (cleared automatically on ackCmdSeq)
  if (state.playerId !== null && state.pendingActions.length > 0) {
    const ownZone = zonePositions.get(state.playerId);
    if (ownZone) {
      for (const entry of state.pendingActions) {
        if (entry.action.kind !== "build") continue;
        const { buildingKind, relX, relY } = entry.action;
        const x = ownZone.x + relX;
        const y = ownZone.y + relY;
        const rhVerts = !isLargeBuilding(buildingKind) ? findLocalRhombusVerts(relX, relY) : null;
        ctx.save();
        ctx.globalAlpha = 0.56;
        ctx.fillStyle = buildingKind === 5 ? "#3f8ca8" : buildingKind === 6 ? "#4f6d9a" : "#4a78c2";
        ctx.strokeStyle = "#81c995";
        ctx.lineWidth = 2;
        if (buildingKind === 1 && rhVerts) {
          drawRhombusPoly(ctx, ownZone.x, ownZone.y, relX, relY, rhVerts, 0.88, ctx.fillStyle, "#81c995", 2);
        } else {
          drawPolygon(ctx, x, y, 30, 6);
        }
        ctx.restore();
      }
    }
  }
}

const renderPosScratch = { x: 0, y: 0 };

export function drawEssenceOrbs(
  ctx: CanvasRenderingContext2D,
  state: ClientGameState,
  alpha: number,
  visionCircles: VisionCircle[],
  now: number,
): void {
  if (state.essence.size === 0) return;

  for (const e of state.essence.values()) {
    const pos = state.getEssenceRenderPos(e.id, alpha, renderPosScratch);
    const x = pos ? pos.x : e.x;
    const y = pos ? pos.y : e.y;
    if (!isPointInVision(x, y, visionCircles)) continue;

    // Slither.io-style size scaling + gentle organic pulse
    const baseR = 4.6 + Math.min(8.2, Math.sqrt(e.amount) * 0.82);
    const pulse = 0.88 + 0.12 * Math.sin(now * 0.0055 + e.id * 1.37);
    const r = baseR * pulse;

    // Soft warm aura glow
    const glowR = r * 2.4;
    const grad = ctx.createRadialGradient(x, y, r * 0.2, x, y, glowR);
    grad.addColorStop(0, "rgba(255, 209, 102, 0.44)");
    grad.addColorStop(0.55, "rgba(232, 197, 132, 0.16)");
    grad.addColorStop(1, "rgba(255, 209, 102, 0)");
    ctx.fillStyle = grad;
    ctx.beginPath();
    ctx.arc(x, y, glowR, 0, Math.PI * 2);
    ctx.fill();

    // Glowing Essence diamond matching top-left Essence HUD icon
    ctx.fillStyle = e.amount >= 40 ? "#ffd166" : "#e8c584";
    ctx.strokeStyle = "#121316";
    ctx.lineWidth = 1.6;
    drawPolygon(ctx, x, y, r, 4);

    ctx.fillStyle = "#fff7d6";
    ctx.beginPath();
    ctx.moveTo(x, y - r * 0.45);
    ctx.lineTo(x + r * 0.45, y);
    ctx.lineTo(x, y + r * 0.45);
    ctx.lineTo(x - r * 0.45, y);
    ctx.closePath();
    ctx.fill();
  }
}

export function drawUnits(
  ctx: CanvasRenderingContext2D,
  state: ClientGameState,
  alpha: number,
  visionCircles: VisionCircle[],
  unitAngles: Map<number, number>,
  now: number,
): void {
  for (const id of unitAngles.keys()) {
    if (!state.units.has(id)) {
      unitAngles.delete(id);
    }
  }

  for (const u of state.units.values()) {
    if (u.ownerId === 0) continue;
    const pos = state.getUnitRenderPos(u.id, alpha, renderPosScratch);
    const x = pos ? pos.x : u.x;
    const y = pos ? pos.y : u.y;
    const isOwn = u.ownerId === state.playerId;
    const isHive = state.isHivePlayer(u.ownerId);
    if (!isOwn && !isPointInVision(x, y, visionCircles)) continue;
    const step = state.unitMotion.prevStep(u.id);
    if (step && step.dx * step.dx + step.dy * step.dy > 0.15) {
      unitAngles.set(u.id, Math.atan2(step.dy, step.dx));
    }
    const angle = unitAngles.get(u.id) ?? -Math.PI / 2;

    if (u.kind === 2) {
      // Титан — тяжёлый гекс с контрастным броне-кольцом и ядром
      ctx.strokeStyle = "#090b0e";
      ctx.lineWidth = 3.5;
      ctx.fillStyle = isOwn ? "#ffd166" : isHive ? "#22c55e" : "#ff6b4a";
      drawPolygon(ctx, x, y, 17, 6);
      ctx.strokeStyle = "#181c24";
      ctx.lineWidth = 2;
      ctx.fillStyle = isOwn ? "#ffe8a3" : isHive ? "#bbf7d0" : "#ffb09c";
      drawPolygon(ctx, x, y, 8.5, 6);
    } else if (u.kind === 1) {
      // Стрелок — яркий ромб с контрастным контуром и светлой сердцевиной
      ctx.strokeStyle = "#090b0e";
      ctx.lineWidth = 3;
      ctx.fillStyle = isOwn ? "#5ce68a" : isHive ? "#4ade80" : "#ff9248";
      drawPolygon(ctx, x, y, 12, 4);
      ctx.strokeStyle = "#090b0e";
      ctx.lineWidth = 1.2;
      ctx.fillStyle = isOwn ? "#e6fff0" : isHive ? "#dcfce7" : "#fff0e0";
      drawPolygon(ctx, x, y, 5, 4);
    } else {
      // Рейдер (0) — направленный истребитель-треугольник с ярким бликом
      ctx.save();
      ctx.translate(x, y);
      ctx.rotate(angle);
      ctx.strokeStyle = "#090b0e";
      ctx.lineWidth = 2.8;
      ctx.lineJoin = "round";
      ctx.fillStyle = isOwn ? "#69b8ff" : isHive ? "#4ade80" : "#ff5757";
      ctx.beginPath();
      ctx.moveTo(12.5, 0);
      ctx.lineTo(-9, -8.5);
      ctx.lineTo(-5.5, 0);
      ctx.lineTo(-9, 8.5);
      ctx.closePath();
      ctx.fill();
      ctx.stroke();

      ctx.fillStyle = isOwn ? "#eef7ff" : isHive ? "#dcfce7" : "#ffe6e6";
      ctx.beginPath();
      ctx.moveTo(7.5, 0);
      ctx.lineTo(-3, -3.5);
      ctx.lineTo(-3, 3.5);
      ctx.closePath();
      ctx.fill();
      ctx.restore();
    }

    // Overheat / distortion sparks VFX when tier_diff > 0 (pressure field)
    if (!isHive) {
      let tierDiff = 0;
      if (isOwn) {
        const ownHq = state.getHqLevel();
        const ownZone = state.zones.get(state.playerId ?? -1);
        const transferring = ownZone !== undefined && (ownZone.flags & 4) !== 0;
        if (ownHq >= 2 && !transferring) {
          const r = Math.hypot(x, y);
          const droneRing =
            r < state.balance.world.ring1_radius
              ? 1
              : r < state.balance.world.ring2_radius
                ? 2
                : 3;
          tierDiff = Math.max(0, ownHq - droneRing);
        }
      } else if ((u.squad & 0x80) !== 0) {
        tierDiff = u.squad & 0x0f;
      }
      if (tierDiff > 0) {
        const intense = tierDiff >= 2;
        const pulse = 0.55 + 0.45 * Math.sin(now * (intense ? 0.03 : 0.018) + u.id);
        const ringR = u.kind === 2 ? 20 : 14;
        ctx.save();
        ctx.strokeStyle = intense
          ? `rgba(255, 68, 56, ${(0.65 + 0.35 * pulse).toFixed(2)})`
          : `rgba(255, 138, 76, ${(0.45 + 0.4 * pulse).toFixed(2)})`;
        ctx.lineWidth = intense ? 2.6 : 1.8;
        ctx.beginPath();
        ctx.arc(x, y, ringR, 0, Math.PI * 2);
        ctx.stroke();
        const sparkCount = intense ? 4 : 2;
        for (let s = 0; s < sparkCount; s++) {
          const sa = now * (intense ? 0.012 : 0.008) + u.id * 1.7 + (s * Math.PI * 2) / sparkCount;
          const sr = ringR + 2 + ((now * 0.03 + s * 5 + u.id) % 6);
          ctx.fillStyle = s === 0 ? "#ffd166" : "#ff6b4a";
          ctx.beginPath();
          ctx.arc(x + Math.cos(sa) * sr, y + Math.sin(sa) * sr, intense ? 2.6 : 2.0, 0, Math.PI * 2);
          ctx.fill();
        }
        ctx.restore();
      }
    }
  }
}

export function drawProjectiles(
  ctx: CanvasRenderingContext2D,
  state: ClientGameState,
  alpha: number,
  visionCircles: VisionCircle[],
): void {
  for (const p of state.projectiles.values()) {
    const pos = state.getProjectileRenderPos(p.id, alpha, renderPosScratch);
    const x = pos ? pos.x : p.x;
    const y = pos ? pos.y : p.y;
    const isOwn = p.ownerId === state.playerId;
    const isHive = state.isHivePlayer(p.ownerId);
    if (!isOwn && !isPointInVision(x, y, visionCircles)) continue;

    if (p.kind === 1) {
      // Archer projectile
      ctx.fillStyle = isOwn ? "#e09f5a" : isHive ? "#22c55e" : "#c95b62";
      ctx.strokeStyle = "#0e1013";
      ctx.lineWidth = 1.5;
      ctx.beginPath();
      ctx.arc(x, y, 5.5, 0, Math.PI * 2);
      ctx.fill();
      ctx.stroke();
    } else if (p.kind === 2) {
      // Plasma ball lightning: wide pulsing radiation aura + glowing core
      const pulse = 1 + 0.06 * Math.sin(performance.now() * 0.015 + p.id);
      const auraR = 72 * pulse;
      ctx.fillStyle = isOwn ? "rgba(56, 189, 248, 0.11)" : isHive ? "rgba(74, 222, 128, 0.11)" : "rgba(251, 113, 133, 0.11)";
      ctx.strokeStyle = isOwn ? "rgba(56, 189, 248, 0.42)" : isHive ? "rgba(74, 222, 128, 0.42)" : "rgba(251, 113, 133, 0.42)";
      ctx.lineWidth = 1.5;
      ctx.beginPath();
      ctx.arc(x, y, auraR, 0, Math.PI * 2);
      ctx.fill();
      ctx.stroke();

      ctx.fillStyle = isOwn ? "rgba(56, 189, 248, 0.34)" : isHive ? "rgba(74, 222, 128, 0.34)" : "rgba(251, 113, 133, 0.34)";
      ctx.beginPath();
      ctx.arc(x, y, 13 * pulse, 0, Math.PI * 2);
      ctx.fill();
      ctx.fillStyle = isOwn ? "#38bdf8" : isHive ? "#4ade80" : "#fb7185";
      ctx.strokeStyle = "#0e1013";
      ctx.lineWidth = 1.4;
      ctx.beginPath();
      ctx.arc(x, y, 7.2, 0, Math.PI * 2);
      ctx.fill();
      ctx.stroke();
      ctx.fillStyle = "#f0f9ff";
      ctx.beginPath();
      ctx.arc(x, y, 3.0, 0, Math.PI * 2);
      ctx.fill();
    } else if (p.kind === 3) {
      // Siege railgun slug
      ctx.fillStyle = isOwn ? "#93c5fd" : isHive ? "#86efac" : "#fca5a5";
      ctx.strokeStyle = "#0e1013";
      ctx.lineWidth = 1.6;
      ctx.beginPath();
      ctx.arc(x, y, 5.5, 0, Math.PI * 2);
      ctx.fill();
      ctx.stroke();
      ctx.fillStyle = "#ffffff";
      ctx.beginPath();
      ctx.arc(x, y, 2.4, 0, Math.PI * 2);
      ctx.fill();
    } else {
      // Autocannon fast tracer
      ctx.fillStyle = isOwn ? "#e8c584" : isHive ? "#4ade80" : "#f28b82";
      ctx.beginPath();
      ctx.arc(x, y, 3.6, 0, Math.PI * 2);
      ctx.fill();
    }
  }
}

export function drawHpBars(
  ctx: CanvasRenderingContext2D,
  state: ClientGameState,
  zonePositions: Map<number, ZonePosition>,
  alpha: number,
  visionCircles: VisionCircle[],
): void {
  for (const b of state.buildings.values()) {
    if (b.hp <= 0 || b.hp >= b.maxHp) continue;
    const zone = zonePositions.get(b.ownerId);
    if (!zone) continue;
    const r = getBuildingRadius(state.balance, b.kind);
    const bx = zone.x + b.relX;
    const by = zone.y + b.relY;
    if (b.ownerId !== state.playerId && !isCircleInVision(bx, by, r, visionCircles)) {
      continue;
    }
    drawBar(ctx, bx, by - r - 8, 32, 4, b.hp / Math.max(1, b.maxHp));
  }

  for (const u of state.units.values()) {
    if (u.hp >= u.maxHp) continue;
    const pos = state.getUnitRenderPos(u.id, alpha, renderPosScratch);
    const x = pos ? pos.x : u.x;
    const y = pos ? pos.y : u.y;
    if (u.ownerId !== state.playerId && !isPointInVision(x, y, visionCircles)) continue;
    drawBar(ctx, x, y - 16, 20, 3, u.hp / Math.max(1, u.maxHp));
  }
}

function drawEffectPass(
  ctx: CanvasRenderingContext2D,
  effects: ClientGameState["effects"],
  overFogOnly: boolean,
): void {
  for (const e of effects) {
    if (Boolean(e.overFog) !== overFogOnly) continue;
    ctx.save();
    ctx.globalAlpha = Math.max(0, e.alpha);
    if (e.fill) {
      ctx.fillStyle = e.fill;
      ctx.beginPath();
      ctx.arc(e.x, e.y, e.radius, 0, Math.PI * 2);
      ctx.fill();
    }
    ctx.strokeStyle = e.color;
    ctx.lineWidth = e.lineWidth ?? 2.5;
    ctx.beginPath();
    ctx.arc(e.x, e.y, e.radius, 0, Math.PI * 2);
    ctx.stroke();
    ctx.restore();
  }
}

export function drawEffects(ctx: CanvasRenderingContext2D, state: ClientGameState): void {
  drawEffectPass(ctx, state.effects, false);
}

export function drawAttractorsOverFog(
  ctx: CanvasRenderingContext2D,
  state: ClientGameState,
  camX: number,
  camY: number,
  zoom: number,
  width: number,
  height: number,
  now: number,
): void {
  const hasOverFogEffects = state.effects.some((e) => e.overFog);
  if (state.attractors.length === 0 && !hasOverFogEffects) return;

  ctx.save();
  ctx.translate(width / 2, height / 2);
  ctx.scale(zoom, zoom);
  ctx.translate(-camX, -camY);

  if (hasOverFogEffects) {
    drawEffectPass(ctx, state.effects, true);
  }

  const pulse = (now % 2200) / 2200;
  const teleTotalSec = Math.max(1, state.balance.pve?.attractor_telegraph_sec ?? 20);
  for (const a of state.attractors) {
    if (a.hp === 0) {
      // 20s spawn telegraph (invulnerable hologram visible through fog of war)
      const remSec = a.maxHp * 0.1;
      const prog = Math.max(0, Math.min(1, 1 - remSec / teleTotalSec));

      const glowR = a.radius * 4.4;
      const grad = ctx.createRadialGradient(a.x, a.y, a.radius * 0.25, a.x, a.y, glowR);
      grad.addColorStop(0, "rgba(124, 242, 212, 0.30)");
      grad.addColorStop(0.5, "rgba(255, 214, 102, 0.14)");
      grad.addColorStop(1, "rgba(124, 242, 212, 0)");
      ctx.fillStyle = grad;
      ctx.beginPath();
      ctx.arc(a.x, a.y, glowR, 0, Math.PI * 2);
      ctx.fill();

      // Inward converging telegraph ring
      const waveR = a.radius + (1 - pulse) * (a.radius * 3.4);
      ctx.strokeStyle = `rgba(124, 242, 212, ${(pulse * 0.65).toFixed(2)})`;
      ctx.lineWidth = 2;
      ctx.setLineDash([8, 6]);
      ctx.beginPath();
      ctx.arc(a.x, a.y, waveR, 0, Math.PI * 2);
      ctx.stroke();
      ctx.setLineDash([]);

      // Ghost octagonal footprint + countdown arc
      ctx.save();
      ctx.translate(a.x, a.y);
      ctx.fillStyle = "rgba(32, 44, 48, 0.42)";
      ctx.strokeStyle = "rgba(124, 242, 212, 0.78)";
      ctx.lineWidth = 2;
      ctx.setLineDash([6, 4]);
      drawPolygon(ctx, 0, 0, a.radius, 8);
      ctx.setLineDash([]);
      ctx.restore();

      const startAng = -Math.PI / 2;
      ctx.strokeStyle = "#ffd166";
      ctx.lineWidth = 4;
      ctx.beginPath();
      ctx.arc(a.x, a.y, a.radius + 7, startAng, startAng + prog * Math.PI * 2);
      ctx.stroke();

      ctx.fillStyle = "#baf7e8";
      ctx.font = "700 12px system-ui, sans-serif";
      ctx.textAlign = "center";
      ctx.fillText(`Маяк через ${Math.ceil(remSec)}с`, a.x, a.y - a.radius - 16);
      continue;
    }

    // Wide luminous beacon glow visible through fog of war
    const glowR = a.radius * 5.2;
    const grad = ctx.createRadialGradient(a.x, a.y, a.radius * 0.4, a.x, a.y, glowR);
    grad.addColorStop(0, "rgba(255, 214, 102, 0.42)");
    grad.addColorStop(0.45, "rgba(92, 230, 180, 0.16)");
    grad.addColorStop(1, "rgba(255, 214, 102, 0)");
    ctx.fillStyle = grad;
    ctx.beginPath();
    ctx.arc(a.x, a.y, glowR, 0, Math.PI * 2);
    ctx.fill();

    // Expanding pulse wave ring
    const waveR = a.radius + pulse * (a.radius * 3.8);
    ctx.strokeStyle = `rgba(255, 214, 102, ${((1 - pulse) * 0.65).toFixed(2)})`;
    ctx.lineWidth = 2.4;
    ctx.beginPath();
    ctx.arc(a.x, a.y, waveR, 0, Math.PI * 2);
    ctx.stroke();

    // Outer octagonal monolith
    ctx.save();
    ctx.translate(a.x, a.y);
    ctx.rotate(now * 0.0005);
    ctx.fillStyle = "#2b2416";
    ctx.strokeStyle = "#ffd166";
    ctx.lineWidth = 3;
    drawPolygon(ctx, 0, 0, a.radius, 8);
    ctx.restore();

    // Inner rotating golden-cyan core crystal
    ctx.save();
    ctx.translate(a.x, a.y);
    ctx.rotate(-now * 0.0014);
    ctx.fillStyle = "#ffd166";
    ctx.strokeStyle = "#0e1013";
    ctx.lineWidth = 2;
    drawPolygon(ctx, 0, 0, a.radius * 0.54, 4);
    ctx.fillStyle = "#7cf2d4";
    drawPolygon(ctx, 0, 0, a.radius * 0.24, 4);
    ctx.restore();

    // Always-visible HP bar + label
    drawBar(ctx, a.x, a.y - a.radius - 14, 52, 5, a.hp / Math.max(1, a.maxHp));
    ctx.fillStyle = "#ffe8a3";
    ctx.font = "700 12px system-ui, sans-serif";
    ctx.textAlign = "center";
    const hpLabel = a.hp >= 10000 ? `${(a.hp / 1000).toFixed(1)}k` : String(a.hp);
    ctx.fillText(`Маяк · ${hpLabel}`, a.x, a.y - a.radius - 22);
  }
  ctx.restore();

  // Off-screen edge directional indicators for nearby attractors
  const pad = 28;
  for (const a of state.attractors) {
    const sx = (a.x - camX) * zoom + width / 2;
    const sy = (a.y - camY) * zoom + height / 2;
    if (sx >= pad && sx <= width - pad && sy >= pad && sy <= height - pad) {
      continue;
    }
    const ang = Math.atan2(sy - height / 2, sx - width / 2);
    const halfW = width / 2 - pad;
    const halfH = height / 2 - pad;
    const cos = Math.cos(ang);
    const sin = Math.sin(ang);
    const tx = Math.abs(cos) > 0.001 ? halfW / Math.abs(cos) : Infinity;
    const ty = Math.abs(sin) > 0.001 ? halfH / Math.abs(sin) : Infinity;
    const t = Math.min(tx, ty);
    const ix = width / 2 + cos * t;
    const iy = height / 2 + sin * t;

    ctx.save();
    ctx.translate(ix, iy);
    ctx.rotate(ang);
    ctx.fillStyle = a.hp === 0 ? "rgba(124, 242, 212, 0.88)" : "rgba(255, 209, 102, 0.9)";
    ctx.strokeStyle = "#0e1013";
    ctx.lineWidth = 2;
    ctx.beginPath();
    ctx.moveTo(10, 0);
    ctx.lineTo(-7, -7);
    ctx.lineTo(-4, 0);
    ctx.lineTo(-7, 7);
    ctx.closePath();
    ctx.fill();
    ctx.stroke();
    ctx.restore();
  }
}
