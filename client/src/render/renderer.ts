// Слой отрисовки арены, баз, зданий, призраков и превью под курсором (PixiJS v8).
// Правило из AGENTS.md: никакой перерисовки статичной геометрии (`graphics.clear()`)
// каждый кадр — арена строится один раз, а все здания/щиты рисуются пулом спрайтов из атласа.

import { Application, Container, Graphics, Sprite, Texture } from "pixi.js";
import { createGameAtlas, GameAtlas } from "./atlas";

// Шаги плоских буферов из `stratio-wasm` (контракт `docs/architecture.md` §5.2).
const BUILDING_STRIDE = 10;
const PREVIEW_STRIDE = 5;
const SHIELD_STRIDE = 4;
const PROJECTILE_STRIDE = 4;
const HP_BAR_STRIDE = 4;

const HP_BAR_WIDTH = 34;
const HP_BAR_HEIGHT = 4.5;
const HP_BAR_OFFSET_Y = -20;

const COLOR_ARENA_FILL = 0x101726;
const COLOR_RING1_STROKE = 0x26466d;
const COLOR_RING2_STROKE = 0x2f3b5c;
const COLOR_ARENA_STROKE = 0x4b5c80;
const COLOR_CENTER_CROSS = 0x1f2b44;

const COLOR_SELF_CORE = 0x38bdf8;
const COLOR_SELF_GEN = 0x0ea5e9;
const COLOR_SELF_TURRET = 0x22d3ee;
const COLOR_ENEMY_CORE = 0xf97316;
const COLOR_ENEMY_GEN = 0xea580c;
const COLOR_ENEMY_TURRET = 0xfb923c;

const COLOR_SELF_PROJ = 0x7dd3fc;
const COLOR_ENEMY_PROJ = 0xfdba74;

const COLOR_PREVIEW_VALID = 0x22c55e;
const COLOR_PREVIEW_INVALID = 0xef4444;

interface HpBarPair {
  bg: Sprite;
  fill: Sprite;
}

export class ArenaRenderer {
  // Корневой контейнер мирового пространства: к нему применяется камера `[cam_x, cam_y, zoom]`.
  private readonly worldLayer: Container;
  // Подслой колец зон застройки (под зданиями, чтобы не перекрывать контуры гексов).
  private readonly zonesLayer: Container;
  // Подслой всех зданий (Ядра, Генераторы Ур. 1/2 и оптимистичные призраки).
  private readonly buildingsLayer: Container;
  // Подслой полупрозрачных стартовых щитов (поверх зданий, чтобы аура мягко накрывала базу).
  private readonly shieldsLayer: Container;
  // Подслой летящих снарядов турелей.
  private readonly projectilesLayer: Container;
  // Подслой полосок HP (рисуется поверх зданий и снарядов только для повреждённых модулей).
  private readonly hpBarsLayer: Container;
  // Процедурный атлас запечённых GPU-текстур, создаваемый 1 раз при старте.
  private readonly atlas: GameAtlas;

  // Пулы переиспользуемых спрайтов: вместо `new Sprite` на каждом кадре
  // мы расширяем пул по мере роста числа объектов, а лишние просто прячем (`visible = false`).
  private readonly zonePool: Sprite[] = [];
  private readonly shieldPool: Sprite[] = [];
  private readonly buildingPool: Sprite[] = [];
  private readonly projectilePool: Sprite[] = [];
  private readonly hpBarPool: HpBarPair[] = [];
  // Один переиспользуемый спрайт для зелёного/красного превью под курсором мыши.
  private readonly previewSprite: Sprite;
  // Один переиспользуемый спрайт прицела активного ручного фокуса базы.
  private readonly focusSprite: Sprite;

  constructor(
    app: Application,
    arenaRadius: number,
    ring1Radius: number,
    ring2Radius: number,
    hexSize: number,
    zoneRadius: number,
  ) {
    this.atlas = createGameAtlas(app, hexSize, zoneRadius);

    this.worldLayer = new Container();
    app.stage.addChild(this.worldLayer);

    // 1. Статичная геометрия арены и 3 колец строится ОДИН раз.
    const arena = new Graphics()
      .circle(0, 0, arenaRadius)
      .fill(COLOR_ARENA_FILL)
      .stroke({ width: 6, color: COLOR_ARENA_STROKE })
      .circle(0, 0, ring2Radius)
      .stroke({ width: 4, color: COLOR_RING2_STROKE })
      .circle(0, 0, ring1Radius)
      .stroke({ width: 4, color: COLOR_RING1_STROKE })
      .moveTo(-80, 0)
      .lineTo(80, 0)
      .moveTo(0, -80)
      .lineTo(0, 80)
      .stroke({ width: 3, color: COLOR_CENTER_CROSS });

    this.zonesLayer = new Container();
    this.buildingsLayer = new Container();
    this.shieldsLayer = new Container();
    this.projectilesLayer = new Container();
    this.hpBarsLayer = new Container();

    this.previewSprite = new Sprite(this.atlas.rhombusLv1[0]);
    this.previewSprite.anchor.set(0.5);
    this.previewSprite.visible = false;

    this.focusSprite = new Sprite(this.atlas.focusRing);
    this.focusSprite.anchor.set(0.5);
    this.focusSprite.visible = false;

    this.worldLayer.addChild(
      arena,
      this.zonesLayer,
      this.buildingsLayer,
      this.previewSprite,
      this.shieldsLayer,
      this.projectilesLayer,
      this.hpBarsLayer,
      this.focusSprite,
    );
  }

  /** Обновляет сцену из свежих `Float32Array` поверх линейной памяти WASM. */
  render(
    cameraBuf: Float32Array,
    shieldsBuf: Float32Array,
    buildingsBuf: Float32Array,
    previewBuf: Float32Array,
    projectilesBuf: Float32Array,
    hpBarsBuf: Float32Array,
    focusMarkerBuf: Float32Array,
    viewportW: number,
    viewportH: number,
  ): void {
    const camX = cameraBuf[0] ?? 0;
    const camY = cameraBuf[1] ?? 0;
    const zoom = cameraBuf[2] ?? 1;

    // Применяем трансформацию камеры: мировая точка `(camX, camY)` всегда оказывается
    // ровно в геометрическом центре окна `(viewportW / 2, viewportH / 2)`.
    this.worldLayer.scale.set(zoom);
    this.worldLayer.position.set(
      viewportW * 0.5 - camX * zoom,
      viewportH * 0.5 - camY * zoom,
    );

    this.renderBaseRingsAndShields(shieldsBuf);
    this.renderBuildings(buildingsBuf);
    this.renderPreview(previewBuf);
    this.renderProjectiles(projectilesBuf);
    this.renderHpBars(hpBarsBuf);
    this.renderFocusMarker(focusMarkerBuf);
  }

  /** Обновляет пулы колец зоны застройки и стартовых щитов из `shieldsBuf` (`stride = 4`). */
  private renderBaseRingsAndShields(shieldsBuf: Float32Array): void {
    const baseCount = Math.floor(shieldsBuf.length / SHIELD_STRIDE);

    // Досоздаём спрайты в пулах, только если на арене стало больше баз, чем было раньше.
    while (this.zonePool.length < baseCount) {
      const zone = new Sprite(this.atlas.zoneRing);
      // Все текстуры атласа запечены симметрично вокруг `(0, 0)`, поэтому `anchor(0.5)`
      // ставит центр круга точно в мировые координаты Ядра.
      zone.anchor.set(0.5);
      this.zonesLayer.addChild(zone);
      this.zonePool.push(zone);

      const shield = new Sprite(this.atlas.shield);
      shield.anchor.set(0.5);
      this.shieldsLayer.addChild(shield);
      this.shieldPool.push(shield);
    }

    for (let i = 0; i < this.zonePool.length; i++) {
      const zone = this.zonePool[i];
      const shield = this.shieldPool[i];
      if (!zone || !shield) {
        continue;
      }

      if (i < baseCount) {
        const off = i * SHIELD_STRIDE;
        const x = shieldsBuf[off] ?? 0;
        const y = shieldsBuf[off + 1] ?? 0;
        const shieldPct = shieldsBuf[off + 2] ?? 0;
        const isSelf = (shieldsBuf[off + 3] ?? 0) > 0.5;

        zone.visible = true;
        zone.position.set(x, y);
        zone.tint = isSelf ? COLOR_SELF_CORE : COLOR_ENEMY_CORE;

        if (shieldPct > 0.001) {
          shield.visible = true;
          shield.position.set(x, y);
          // Щит плавно тускнеет к концу 40 секунд.
          shield.alpha = 0.25 + 0.75 * shieldPct;
          shield.tint = isSelf ? COLOR_SELF_CORE : COLOR_ENEMY_CORE;
        } else {
          shield.visible = false;
        }
      } else {
        zone.visible = false;
        shield.visible = false;
      }
    }
  }

  /**
   * Обновляет пул спрайтов всех зданий из `buildingsBuf` (`stride = 10`).
   * Формат записи: `[x, y, kind, slot_rot, level, owner_color, hp_pct, repair_pct, is_paused, is_ghost]`.
   */
  private renderBuildings(buildingsBuf: Float32Array): void {
    const count = Math.floor(buildingsBuf.length / BUILDING_STRIDE);

    while (this.buildingPool.length < count) {
      const sprite = new Sprite(this.atlas.core);
      sprite.anchor.set(0.5);
      this.buildingsLayer.addChild(sprite);
      this.buildingPool.push(sprite);
    }

    for (let i = 0; i < this.buildingPool.length; i++) {
      const sprite = this.buildingPool[i];
      if (!sprite) {
        continue;
      }

      if (i < count) {
        const off = i * BUILDING_STRIDE;
        const x = buildingsBuf[off] ?? 0;
        const y = buildingsBuf[off + 1] ?? 0;
        const kind = Math.round(buildingsBuf[off + 2] ?? 0);
        const slotRot = Math.round(buildingsBuf[off + 3] ?? 0);
        const level = Math.round(buildingsBuf[off + 4] ?? 1);
        // `owner_color`: `0.0` = свой игрок, `1.0` = враг.
        const isSelf = (buildingsBuf[off + 5] ?? 0) < 0.5;
        // `is_ghost`: `1.0` = локально предсказанная стройка/апгрейд до ответа сервера.
        const isGhost = (buildingsBuf[off + 9] ?? 0) > 0.5;

        sprite.visible = true;
        sprite.position.set(x, y);
        sprite.texture = this.pickTexture(kind, slotRot, level);
        // Призрак рисуется полупрозрачным, а после подтверждения `last_ack_seq` становится `1.0`.
        sprite.alpha = isGhost ? 0.45 : 1.0;

        // Текстуры в атласе белые, поэтому цвет владельца задаётся дешёвым `tint` на GPU.
        if (kind === 0) {
          sprite.tint = isSelf ? COLOR_SELF_CORE : COLOR_ENEMY_CORE;
        } else if (kind === 2) {
          sprite.tint = isSelf ? COLOR_SELF_TURRET : COLOR_ENEMY_TURRET;
        } else {
          sprite.tint = isSelf ? COLOR_SELF_GEN : COLOR_ENEMY_GEN;
        }
      } else {
        sprite.visible = false;
      }
    }
  }

  /** Обновляет зелёное/красное превью под курсором из `previewBuf` (`stride = 5`). */
  private renderPreview(previewBuf: Float32Array): void {
    // Пустой буфер означает, что курсор вне зоны стройки или не наведён на валидную цель.
    if (previewBuf.length < PREVIEW_STRIDE) {
      this.previewSprite.visible = false;
      return;
    }

    const x = previewBuf[0] ?? 0;
    const y = previewBuf[1] ?? 0;
    const kind = Math.round(previewBuf[2] ?? 1);
    const slotRot = Math.round(previewBuf[3] ?? 0);
    const isValid = (previewBuf[4] ?? 0) > 0.5;

    this.previewSprite.visible = true;
    this.previewSprite.position.set(x, y);
    this.previewSprite.texture = this.pickTexture(kind, slotRot, 1);
    this.previewSprite.tint = isValid ? COLOR_PREVIEW_VALID : COLOR_PREVIEW_INVALID;
    this.previewSprite.alpha = 0.52;
  }

  /** Обновляет пул спрайтов летящих снарядов из `projectilesBuf` (`stride = 4`). */
  private renderProjectiles(projectilesBuf: Float32Array): void {
    const count = Math.floor(projectilesBuf.length / PROJECTILE_STRIDE);

    while (this.projectilePool.length < count) {
      const sprite = new Sprite(this.atlas.projectile);
      sprite.anchor.set(0.5);
      this.projectilesLayer.addChild(sprite);
      this.projectilePool.push(sprite);
    }

    for (let i = 0; i < this.projectilePool.length; i++) {
      const sprite = this.projectilePool[i];
      if (!sprite) {
        continue;
      }
      if (i < count) {
        const off = i * PROJECTILE_STRIDE;
        const x = projectilesBuf[off] ?? 0;
        const y = projectilesBuf[off + 1] ?? 0;
        const angle = projectilesBuf[off + 2] ?? 0;
        const isSelf = (projectilesBuf[off + 3] ?? 0) > 0.5;

        sprite.visible = true;
        sprite.position.set(x, y);
        sprite.rotation = angle;
        sprite.tint = isSelf ? COLOR_SELF_PROJ : COLOR_ENEMY_PROJ;
      } else {
        sprite.visible = false;
      }
    }
  }

  /** Обновляет полоски HP повреждённых/чинящихся зданий из `hpBarsBuf` (`stride = 4`). */
  private renderHpBars(hpBarsBuf: Float32Array): void {
    const count = Math.floor(hpBarsBuf.length / HP_BAR_STRIDE);

    while (this.hpBarPool.length < count) {
      const bg = new Sprite(this.atlas.hpPixel);
      bg.tint = 0x0b0f17;
      bg.alpha = 0.8;
      bg.width = HP_BAR_WIDTH + 2;
      bg.height = HP_BAR_HEIGHT + 2;

      const fill = new Sprite(this.atlas.hpPixel);
      fill.height = HP_BAR_HEIGHT;

      this.hpBarsLayer.addChild(bg, fill);
      this.hpBarPool.push({ bg, fill });
    }

    for (let i = 0; i < this.hpBarPool.length; i++) {
      const bar = this.hpBarPool[i];
      if (!bar) {
        continue;
      }
      if (i < count) {
        const off = i * HP_BAR_STRIDE;
        const x = hpBarsBuf[off] ?? 0;
        const y = (hpBarsBuf[off + 1] ?? 0) + HP_BAR_OFFSET_Y;
        const hpPct = Math.max(0, Math.min(1, hpBarsBuf[off + 2] ?? 0));
        const isRepairing = (hpBarsBuf[off + 3] ?? 0) > 0.5;

        const left = x - HP_BAR_WIDTH * 0.5;
        bar.bg.visible = true;
        bar.bg.position.set(left - 1, y - 1);

        bar.fill.visible = true;
        bar.fill.position.set(left, y);
        bar.fill.width = Math.max(1, HP_BAR_WIDTH * hpPct);
        bar.fill.tint = isRepairing
          ? 0x38bdf8
          : hpPct > 0.5
            ? 0x22c55e
            : hpPct > 0.25
              ? 0xfacc15
              : 0xef4444;
      } else {
        bar.bg.visible = false;
        bar.fill.visible = false;
      }
    }
  }

  /** Показывает прицельное кольцо активного ручного фокуса базы (если он задан). */
  private renderFocusMarker(focusMarkerBuf: Float32Array): void {
    if (focusMarkerBuf.length < 2) {
      this.focusSprite.visible = false;
      return;
    }
    this.focusSprite.visible = true;
    this.focusSprite.position.set(focusMarkerBuf[0] ?? 0, focusMarkerBuf[1] ?? 0);
  }

  /** Подбирает текстуру из атласа по типу здания (`Core`/`Generator`/`Turret`), номеру ромба и уровню. */
  private pickTexture(kind: number, slotRot: number, level: number): Texture {
    if (kind === 0) {
      return this.atlas.core;
    }
    if (kind === 2) {
      return level >= 2 ? this.atlas.turretLv2 : this.atlas.turretLv1;
    }
    const idx: 0 | 1 | 2 = slotRot === 1 ? 1 : slotRot === 2 ? 2 : 0;
    return level >= 2 ? this.atlas.rhombusLv2[idx] : this.atlas.rhombusLv1[idx];
  }
}
