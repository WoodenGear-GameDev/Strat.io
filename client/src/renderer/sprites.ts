/**
 * Общий кэш предрендеренных текстур (`TextureCache`) и пул спрайтов (`SpritePool`) для PixiJS v8.
 * Убирает ежекадровую CPU-триангуляцию `Graphics.clear()` для зданий, дронов и кристаллов.
 */
import { Container, Graphics, Rectangle, Sprite, type Renderer, type Texture } from "pixi.js";

/** Кэширует векторные `Graphics` в `Texture` по строковому ключу с симметричным центром `(0, 0)`. */
export class TextureCache {
  private readonly map = new Map<string, Texture>();

  constructor(private readonly renderer: Renderer) {}

  /**
   * Возвращает закэшированную текстуру или запекает новую.
   * Симметричный `frame: [-halfSize..+halfSize]` гарантирует совпадение `(0, 0)` внутри `draw`
   * с `sprite.anchor.set(0.5, 0.5)` при вращении стволов и дронов.
   */
  getOrCreate(key: string, halfSize: number, draw: (g: Graphics) => void): Texture {
    let tex = this.map.get(key);
    if (tex) {
      return tex;
    }
    const g = new Graphics();
    draw(g);
    tex = this.renderer.generateTexture({
      target: g,
      resolution: 2,
      antialias: true,
      frame: new Rectangle(-halfSize, -halfSize, halfSize * 2, halfSize * 2),
    });
    g.destroy();
    this.map.set(key, tex);
    return tex;
  }
}

/** Пул спрайтов внутри одного `Container`: переиспользует `Sprite` без аллокаций и `addChild`/`removeChild` на кадре. */
export class SpritePool {
  readonly container = new Container();
  private readonly pool: Sprite[] = [];
  private used = 0;

  beginFrame(): void {
    this.used = 0;
  }

  acquire(
    tex: Texture,
    x: number,
    y: number,
    rotation = 0,
    scale = 1,
    alpha = 1,
  ): Sprite {
    let sp = this.pool[this.used];
    if (!sp) {
      sp = new Sprite(tex);
      sp.anchor.set(0.5, 0.5);
      this.pool.push(sp);
      this.container.addChild(sp);
    } else {
      if (sp.texture !== tex) {
        sp.texture = tex;
      }
      sp.visible = true;
    }
    sp.position.set(x, y);
    sp.rotation = rotation;
    sp.scale.set(scale);
    sp.alpha = alpha;
    this.used += 1;
    return sp;
  }

  endFrame(): void {
    for (let i = this.used; i < this.pool.length; i += 1) {
      this.pool[i].visible = false;
    }
  }
}
