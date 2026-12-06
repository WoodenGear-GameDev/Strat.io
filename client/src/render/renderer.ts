// Слой отрисовки арены и точек на PixiJS v8.
// Правило из AGENTS.md: никакой перерисовки статичной геометрии (`graphics.clear()`)
// каждый кадр — арена и 3 кольца строятся один раз, а точки переиспользуются из пула.

import { Application, Container, Graphics } from "pixi.js";

// Размер записи одной точки в `dots_buf`: `[x, y, is_self]`.
const DOT_STRIDE = 3;

const COLOR_ARENA_FILL = 0x101726;
const COLOR_RING1_STROKE = 0x26466d;
const COLOR_RING2_STROKE = 0x2f3b5c;
const COLOR_ARENA_STROKE = 0x4b5c80;
const COLOR_CENTER_CROSS = 0x1f2b44;
const COLOR_SELF_DOT = 0x38bdf8;
const COLOR_OTHER_DOT = 0xf97316;

export class ArenaRenderer {
  // Контейнер мирового пространства: трансформируется по камере `[cam_x, cam_y, zoom]`.
  private readonly worldLayer: Container;
  private readonly dotRadius: number;
  // Пул кругов-точек: создаём геометрию один раз и лишь обновляем position/tint/visible.
  private readonly dotPool: Graphics[] = [];

  constructor(
    app: Application,
    arenaRadius: number,
    ring1Radius: number,
    ring2Radius: number,
    dotRadius: number,
  ) {
    this.dotRadius = dotRadius;
    this.worldLayer = new Container();
    app.stage.addChild(this.worldLayer);

    // Статичная геометрия арены и 3 колец строится ОДИН раз (API PixiJS v8: форма -> стиль).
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

    this.worldLayer.addChild(arena);
  }

  // Применяет свежие буферы из памяти WASM к сцене PixiJS.
  render(
    cameraBuf: Float32Array,
    dotsBuf: Float32Array,
    viewportW: number,
    viewportH: number,
  ): void {
    const camX = cameraBuf[0] ?? 0;
    const camY = cameraBuf[1] ?? 0;
    const zoom = cameraBuf[2] ?? 1;

    // Мировая точка `(camX, camY)` всегда оказывается ровно в центре экрана.
    this.worldLayer.scale.set(zoom);
    this.worldLayer.position.set(
      viewportW * 0.5 - camX * zoom,
      viewportH * 0.5 - camY * zoom,
    );

    const dotCount = Math.floor(dotsBuf.length / DOT_STRIDE);

    // Расширяем пул при появлении новых игроков.
    while (this.dotPool.length < dotCount) {
      const circle = new Graphics()
        .circle(0, 0, this.dotRadius)
        .fill(0xffffff);
      this.worldLayer.addChild(circle);
      this.dotPool.push(circle);
    }

    // Обновляем активные точки и прячем неиспользуемые слоты пула.
    for (let i = 0; i < this.dotPool.length; i++) {
      const sprite = this.dotPool[i];
      if (!sprite) {
        continue;
      }
      if (i < dotCount) {
        const base = i * DOT_STRIDE;
        const x = dotsBuf[base] ?? 0;
        const y = dotsBuf[base + 1] ?? 0;
        const isSelf = (dotsBuf[base + 2] ?? 0) > 0.5;
        sprite.visible = true;
        sprite.position.set(x, y);
        sprite.tint = isSelf ? COLOR_SELF_DOT : COLOR_OTHER_DOT;
      } else {
        sprite.visible = false;
      }
    }
  }
}
