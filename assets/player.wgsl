struct Varying {
    @builtin(position) pos: vec4f,
    @location(0) uv: vec2f,
    @location(1) color: vec4f,
}
@vertex fn vs(@location(0) pos:vec2f, @location(1) uv:vec2f, @location(2) color:vec4f) -> Varying {
    return Varying(vec4f(pos,0.0,1.0),uv,color);
}
@group(0) @binding(0) var tex: texture_2d<f32>;
@group(0) @binding(1) var linear_clamp: sampler;
@fragment fn ps(input: Varying) -> @location(0) vec4f {
    return input.color * textureSample(tex,linear_clamp,input.uv);
}
