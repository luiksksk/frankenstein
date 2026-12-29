// How many groups a mesh draw has, and where in the memory they write, for a card without mesh shaders (src/render/flat.rs): the arguments of a dispatch
// and of a draw. Memory is given out here, on the card, for it alone knows most of the numbers. Many of these run at once.
//
// dxc -T cs_6_6 -E main -Qstrip_debug -Qstrip_reflect -Fo flat_arguments.dxil flat_arguments.hlsl
cbuffer Words : register(b0) {
    uint vertices; // to draw of each group; 0: the counters are to begin at nothing
    uint slot;     // where the arguments go, in bytes
    uint bytes;    // of a group
    uint room;     // the memory for groups, in 256 bytes
    uint counter;  // where it says how much of that is given out, in bytes; when they are to begin at nothing, how many bytes of them
    uint known;    // the number of groups, or all ones: `given` says it
    uint data;     // where the memory for groups begins, in bytes
    uint sum;      // whether what is wanted is to be summed up
};
ByteAddressBuffer given : register(t0, space1);
RWByteAddressBuffer memory : register(u0, space1);
RWByteAddressBuffer sums : register(u1, space1);

[numthreads(1, 1, 1)]
void main() {
    if (vertices == 0) {
        for (uint i = 0; i < counter; i += 16) {
            memory.Store4(i, uint4(0, 0, 0, 0));
        }
        return;
    }
    uint wanted = known;
    if (known == 0xffffffff) {
        // (A place nobody has written yet may hold anything: more than any mesh draw may have is none.)
        uint3 groups = given.Load3(0);
        wanted = groups.x > 65535 || groups.y == 0 || groups.z == 0 ? 0 : groups.x;
    }
    uint at = 0;
    uint n = wanted;
    if (wanted != 0) {
        uint size = wanted * (bytes >> 8) + ((wanted * (bytes & 255) + 255) >> 8);
        memory.InterlockedAdd(counter, min(size, room), at);
        if (at + size > room) {
            n = at < room ? min(wanted, ((room - at) << 8) / bytes) : 0;
        }
    }
    // (The programs get the address of the fourth word: it says how many bytes behind it the groups begin.)
    memory.Store4(slot, uint4(n, 1, 1, data + (min(at, room) << 8) - (slot + 12)));
    memory.Store4(slot + 16, uint4(vertices, n, 0, 0));
    if (sum != 0) {
        uint before;
        sums.InterlockedAdd(0, wanted == 0 ? 1 : 0, before);
        sums.InterlockedAdd(4, wanted, before);
        sums.InterlockedAdd(8, (wanted * (bytes >> 4) + 255) >> 4, before);
        sums.InterlockedMax(12, wanted, before);
        sums.InterlockedAdd(16, n < wanted ? 1 : 0, before);
        sums.InterlockedMax(20, at, before);
    }
}
