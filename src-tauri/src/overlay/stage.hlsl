// Words and boxes, already placed on the screen by stage.rs.

Texture2D picture : register(t0);
SamplerState smooth : register(s0);

struct Corner // Must match `Corner` in stage.rs.
{
    float2 position : POSITION; // -1 to 1 across the screen
    float2 at : AT;             // in the picture, or pixels from the middle of a box
    float4 color : COLOR;       // premultiplied
    float2 part : PART;         // left and right end of the part of the picture that counts,
                                // or for boxes how round their corners are
    float3 shape : SHAPE;       // half the size of a box and how soft its edges are, or for
                                // pictures 0 and how far they are blurred across and down
};

struct Pixel
{
    float4 position : SV_Position;
    float2 at : AT;
    float4 color : COLOR;
    nointerpolation float2 part : PART;
    float3 shape : SHAPE;
};

Pixel vs(Corner corner)
{
    Pixel pixel;
    pixel.position = float4(corner.position, 0, 1);
    pixel.at = corner.at;
    pixel.color = corner.color;
    pixel.part = corner.part;
    pixel.shape = corner.shape;
    return pixel;
}

// How much of the picture's ink is here. Blurred ink is averaged from around, using smaller
// copies of the picture so that nothing between the samples is missed.
float ink(float2 at, float2 blur, float2 part)
{
    if (blur.x <= 0)
        return picture.Sample(smooth, at).a;
    float2 size;
    picture.GetDimensions(size.x, size.y);
    float2 apart = 0.75 * blur;
    float level = log2(max(apart.x * size.x, 1));
    float ink = 0, all = 0;
    for (int y = -2; y <= 2; y++)
    {
        for (int x = -2; x <= 2; x++)
        {
            float2 from = at + float2(x, y) * apart;
            float weight = exp(-0.28 * (x * x + y * y));
            all += weight;
            if (from.x >= part.x && from.x <= part.y)
                ink += weight * picture.SampleLevel(smooth, from, level).a;
        }
    }
    return ink / all;
}

float4 ps(Pixel pixel) : SV_Target
{
    float2 soft = max(fwidth(pixel.at), pixel.shape.z);
    float2 inside = smoothstep(0, 1, 0.5 + (pixel.shape.xy - abs(pixel.at)) / soft);
    float covered;
    if (pixel.shape.x <= 0)
        covered = ink(pixel.at, pixel.shape.yz, pixel.part);
    else if (pixel.part.x <= 0)
        covered = inside.x * inside.y;
    else
    {
        float2 beyond = abs(pixel.at) - pixel.shape.xy + pixel.part.x;
        float distance = length(max(beyond, 0)) + min(max(beyond.x, beyond.y), 0) - pixel.part.x;
        covered = smoothstep(0, 1, 0.5 - distance / max(soft.x, soft.y));
    }
    return pixel.color * covered;
}
