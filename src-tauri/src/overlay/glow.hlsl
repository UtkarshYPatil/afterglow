// Edge glow. Every strip evaluates the same function of screen position, so they join without seams.

cbuffer Frame : register(b0) // Must match `Constants` in glow.rs.
{
    float2 screen; // monitor size in pixels
    float2 offset; // this strip's top-left corner on the monitor
    float3 color_a; // linear RGB
    float phase;    // 0 to 2*pi; only whole multiples are used, so it can wrap
    float3 bridge; // vivid color between the two, so they don't blend to gray
    float level;   // 0 hidden, 1 fully visible
    float3 color_b;
    float reach;  // how far the glow extends, in pixels
    float rim;    // width of the bright line at the edge, in pixels
    float corner; // corner radius of that line, in pixels
    float2 unused;
};

float4 vs(uint id : SV_VertexID) : SV_Position
{
    // One triangle that covers the whole strip.
    return float4(id == 1 ? 3 : -1, id == 2 ? -3 : 1, 0, 1);
}

float4 ps(float4 position : SV_Position) : SV_Target
{
    float2 pixel = position.xy + offset;
    float2 middle = screen * 0.5;
    float2 from_middle = pixel - middle;

    // Position around the border as an angle.
    float2 unit = from_middle / middle;
    float around = atan2(unit.y, unit.x);
    float blend = smoothstep(0, 1, 0.5 + 0.42 * sin(around + phase) + 0.18 * sin(2 * around - phase));
    float swell = 0.86 + 0.09 * sin(3 * around + 2 * phase) + 0.05 * sin(5 * around - 3 * phase);

    // Soft light from the nearest side and the nearest top or bottom edge, added like real light.
    float2 to_edge = middle - abs(from_middle);
    float2 fade = saturate(1 - to_edge / (reach * swell));
    fade = fade * fade * (0.35 + 0.35 * fade);
    float soft = 1 - (1 - fade.x) * (1 - fade.y);

    // Bright line along the edge, following rounded corners.
    float2 q = corner - to_edge;
    float depth = max(corner - length(max(q, 0)) - min(max(q.x, q.y), 0), 0);
    float bright = 0.6 * exp(-depth / rim) * saturate(1 - depth / reach);

    float alpha = (1 - (1 - soft) * (1 - bright)) * level;
    float3 color = blend < 0.5 ? lerp(color_a, bridge, 2 * blend) : lerp(bridge, color_b, 2 * blend - 1);
    color = pow(color, 1 / 2.2);

    // Tiny noise hides the visible steps a long, faint gradient would otherwise show.
    float noise = frac(52.9829189 * frac(dot(pixel, float2(0.06711056, 0.00583715)))) - 0.5;
    alpha = alpha > 0 ? saturate(alpha + noise / 255) : 0;
    return float4(color * alpha, alpha);
}
