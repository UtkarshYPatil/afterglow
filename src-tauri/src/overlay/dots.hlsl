// Dots that fly from old words to their place in a shape, and from there into new words. Where
// each one is depends only on the time, so nothing has to be kept from frame to frame.

cbuffer View : register(b0) // Must match `View` in dots.rs.
{
    float2 screen;
    float2 middle;  // of the shape, on the screen
    float2 pivot;   // what the shape turns around, from its middle
    float2 pointer; // the mouse, on the screen
    float3 color;
    float level;
    float time;
    float turn;        // how far the shape has turned, in radians
    float turn_before; // the same a moment ago
    float size;        // of a dot
    float shine;       // 1 for the gleam of a record
    float reach;       // how close to the mouse dots make way
    float2 unused;
};

static const float OUT_TIME = 0.5;
static const float IN_TIME = 0.34;
static const float LAND_TIME = 0.14; // dots fade once they have landed, as the word takes over
static const float MOMENT = 0.016;
static const float EDGE = 1.6;
static const float PI = 3.14159265;

struct Dot // Must match `Dot` in dots.rs.
{
    float2 home : HOME;
    float2 old : OLD;     // in the words before, if `leaves` is not long ago
    float2 next : NEXT;   // in the words now, if `goes` is not far away
    float comes : COMES;  // when it set off for the old words
    float4 fate : FATE;   // leaves, goes, light, chance
};

struct Pixel
{
    float4 position : SV_Position;
    float2 at : AT;
    nointerpolation float2 half_size : HALF;
    nointerpolation float alpha : ALPHA;
};

float2 turned(float2 at, float angle)
{
    float s, c;
    sincos(angle, s, c);
    at -= pivot;
    return float2(at.x * c - at.y * s, at.x * s + at.y * c) + pivot;
}

// Shares of the way: x still in the old words, y already in the new ones.
float2 shares(Dot dot, float at_time)
{
    // It may have to leave before it has quite arrived.
    float came = smoothstep(0, 1, (at_time - dot.comes) / IN_TIME);
    return float2(
        came * (1 - smoothstep(0, 1, (at_time - dot.fate.x) / OUT_TIME)),
        smoothstep(0, 1, (at_time - dot.fate.y) / IN_TIME));
}

float2 place(Dot dot, float at_time, float angle)
{
    float2 share = shares(dot, at_time);
    float2 home = turned(dot.home, angle);
    float2 back = dot.old - home;
    float2 on = dot.next - home;
    float2 at = home + back * share.x + on * share.y;
    // Every dot takes a curve of its own.
    float bend = 0.7 * (dot.fate.w - 0.5);
    at += bend * sin(PI * share.x) * float2(-back.y, back.x);
    at += bend * sin(PI * share.y) * float2(-on.y, on.x);
    at += middle;
    float2 from_pointer = at - pointer;
    float distance = max(length(from_pointer), 1);
    return at + from_pointer / distance * 0.8 * max(reach - distance, 0);
}

Pixel vs(Dot dot, uint corner : SV_VertexID)
{
    float2 now = place(dot, time, turn);
    float2 path = now - place(dot, time - MOMENT, turn_before);
    float distance = length(path);
    float2 along = distance > 0.01 ? path / distance : float2(1, 0);

    // Fast dots leave a streak.
    Pixel pixel;
    pixel.half_size = float2(size + min(distance, 14 * size) / 2, size);
    pixel.at = (pixel.half_size + EDGE) * float2(corner & 1 ? 1 : -1, corner & 2 ? 1 : -1);
    float2 at = now + along * pixel.at.x + float2(-along.y, along.x) * pixel.at.y;
    pixel.position = float4(at.x / screen.x * 2 - 1, 1 - at.y / screen.y * 2, 0, 1);

    float light = dot.fate.z;
    if (shine > 0)
    {
        float2 around = now - middle - pivot;
        float gleam = pow(abs(cos(atan2(around.y, around.x) - 0.9)), 9);
        light *= 0.6 + 1.5 * gleam;
    }
    float2 share = shares(dot, time);
    float2 flying = 4 * share * (1 - share);
    float alpha = lerp(saturate(light), 1, saturate(1.4 * max(flying.x, flying.y)));
    // Once it has landed, the word itself is there, until the dot leaves again.
    float landed = saturate((time - dot.comes - IN_TIME) / LAND_TIME);
    alpha *= max(1 - landed, saturate((time - dot.fate.x) / 0.04));
    alpha *= 1 - saturate((time - dot.fate.y - IN_TIME) / LAND_TIME);
    pixel.alpha = alpha * level;
    return pixel;
}

float4 ps(Pixel pixel) : SV_Target
{
    float beyond = max(abs(pixel.at.x) - pixel.half_size.x + pixel.half_size.y, 0);
    float distance = length(float2(beyond, pixel.at.y)) - pixel.half_size.y;
    float core = saturate(0.5 - distance);
    // A dark edge, to show on white.
    float edge = 0.3 * saturate(1 - distance / EDGE) * (1 - core);
    return float4(color * core, core + edge) * pixel.alpha;
}
