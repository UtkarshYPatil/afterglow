// Words and boxes, already placed on the screen by stage.rs.

Texture2D picture : register(t0);
SamplerState smooth : register(s0);

struct Corner // Must match `Corner` in stage.rs.
{
    float2 position : POSITION; // -1 to 1 across the screen
    float2 at : AT;             // in the picture, or pixels from the middle of a box
    float4 color : COLOR;       // premultiplied
    float3 shape : SHAPE;       // half the size of a box and how soft its edges are; 0 for pictures
};

struct Pixel
{
    float4 position : SV_Position;
    float2 at : AT;
    float4 color : COLOR;
    nointerpolation float3 shape : SHAPE;
};

Pixel vs(Corner corner)
{
    Pixel pixel;
    pixel.position = float4(corner.position, 0, 1);
    pixel.at = corner.at;
    pixel.color = corner.color;
    pixel.shape = corner.shape;
    return pixel;
}

float4 ps(Pixel pixel) : SV_Target
{
    float2 soft = max(fwidth(pixel.at), pixel.shape.z);
    float2 inside = smoothstep(0, 1, 0.5 + (pixel.shape.xy - abs(pixel.at)) / soft);
    float covered = pixel.shape.x > 0 ? inside.x * inside.y : picture.SampleLevel(smooth, pixel.at, 0).a;
    return pixel.color * covered;
}
