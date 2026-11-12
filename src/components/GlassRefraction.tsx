/** 静态位移滤镜，只供局部玻璃背景层引用，不对正文或表格施加滤镜。 */
export function GlassRefraction() {
  return (
    <svg
      aria-hidden="true"
      focusable="false"
      width="0"
      height="0"
      style={{ position: "absolute", pointerEvents: "none", overflow: "hidden" }}
    >
      <defs>
        <filter
          id="liquid-refraction"
          x="-10%"
          y="-10%"
          width="120%"
          height="120%"
          colorInterpolationFilters="sRGB"
        >
          <feTurbulence
            type="fractalNoise"
            baseFrequency="0.012 0.035"
            numOctaves="2"
            seed="17"
            result="glass-noise"
          />
          <feGaussianBlur in="glass-noise" stdDeviation="2" result="glass-map" />
          <feDisplacementMap
            in="SourceGraphic"
            in2="glass-map"
            scale="12"
            xChannelSelector="R"
            yChannelSelector="G"
          />
        </filter>
      </defs>
    </svg>
  );
}
