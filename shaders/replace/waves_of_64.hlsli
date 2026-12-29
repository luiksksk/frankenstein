// For AMD's cards before the RX 5000 (`Card::wide`): their waves have 64 lanes and no fewer, and they refuse a program that requires 32. Put in front
// of a program of ours when it is compiled for them (`crates/suspect-pack/build.rs`). Two of its waves of 32 are the halves of one there, and what a lane
// asks its wave is asked of its own half; `bitcode/opt/halves.rs` does the same to the translated ones. Quads lie inside a half.
//
// SUSPECT_NATIVE_ONE_WAVE: its groups have at most 32 threads, so there is one half only.
#ifndef SUSPECT_NATIVE_ONE_WAVE
bool halves_upper() { return WaveGetLaneIndex() >= 32u; }
uint halves_lane() { return WaveGetLaneIndex() & 31u; }
uint halves_word(bool yes) { uint4 all = WaveActiveBallot(yes); return halves_upper() ? all.y : all.x; }
uint4 halves_ballot(bool yes) { return uint4(halves_word(yes), 0u, 0u, 0u); }
bool halves_any(bool yes) { return halves_word(yes) != 0u; }
bool halves_all(bool yes) { return halves_word(!yes) == 0u; }
uint halves_count(bool yes) { return countbits(halves_word(yes)); }
uint halves_count_before(bool yes) { return countbits(halves_word(yes) & ((1u << halves_lane()) - 1u)); }
bool halves_is_first() { return halves_lane() == firstbitlow(halves_word(true)); }
template<typename T> T halves_at(T x, uint lane) { return WaveReadLaneAt(x, lane & 31u | (halves_upper() ? 32u : 0u)); }
// (The lanes that are read are the same for the whole wave, which is quicker than one that differs. Of a half nobody is in it is any lane.)
template<typename T> T halves_first_of(T x, bool upper)
{
    uint4 all = WaveActiveBallot(true);
    return WaveReadLaneAt(x, upper ? firstbitlow(all.y) & 31u | 32u : firstbitlow(all.x) & 31u);
}
template<typename T> T halves_first(T x)
{
    T low = halves_first_of(x, false), high = halves_first_of(x, true);
    if (halves_upper()) return high;
    return low;
}
// The least and the most: the other half says what one of this half says, which changes nothing.
template<typename T> T halves_min(T x)
{
    T low = halves_first_of(x, false), high = halves_first_of(x, true);
    if (halves_upper()) high = x; else low = x;
    low = WaveActiveMin(low); high = WaveActiveMin(high);
    if (halves_upper()) return high;
    return low;
}
template<typename T> T halves_max(T x)
{
    T low = halves_first_of(x, false), high = halves_first_of(x, true);
    if (halves_upper()) high = x; else low = x;
    low = WaveActiveMax(low); high = WaveActiveMax(high);
    if (halves_upper()) return high;
    return low;
}
template<typename T> T halves_sum(T x)
{
    T low = (T)0, high = (T)0;
    if (halves_upper()) high = x; else low = x;
    low = WaveActiveSum(low); high = WaveActiveSum(high);
    if (halves_upper()) return high;
    return low;
}
template<typename T> T halves_or(T x)
{
    T low = (T)0, high = (T)0;
    if (halves_upper()) high = x; else low = x;
    low = WaveActiveBitOr(low); high = WaveActiveBitOr(high);
    if (halves_upper()) return high;
    return low;
}
#define WaveGetLaneIndex halves_lane
#define WaveActiveBallot halves_ballot
#define WaveActiveAnyTrue halves_any
#define WaveActiveAllTrue halves_all
#define WaveActiveCountBits halves_count
#define WavePrefixCountBits halves_count_before
#define WaveIsFirstLane halves_is_first
#define WaveReadLaneAt halves_at
#define WaveReadLaneFirst halves_first
#define WaveActiveMin halves_min
#define WaveActiveMax halves_max
#define WaveActiveSum halves_sum
#define WaveActiveBitOr halves_or
// (Nobody asks for these; whoever comes to is to say what they are here.)
#define WaveActiveBitAnd NO_HALVES_OF_THIS
#define WaveActiveBitXor NO_HALVES_OF_THIS
#define WaveActiveProduct NO_HALVES_OF_THIS
#define WaveActiveAllEqual NO_HALVES_OF_THIS
#define WavePrefixSum NO_HALVES_OF_THIS
#define WavePrefixProduct NO_HALVES_OF_THIS
#endif
uint halves_lanes() { return 32u; }
#define WaveGetLaneCount halves_lanes
#define WaveSize(lanes) WaveSize(64)
