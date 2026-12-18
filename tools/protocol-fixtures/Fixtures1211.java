import com.mojang.authlib.GameProfile;
import com.mojang.authlib.properties.Property;
import io.netty.buffer.ByteBuf;
import io.netty.buffer.Unpooled;
import io.netty.channel.embedded.EmbeddedChannel;
import it.unimi.dsi.fastutil.ints.Int2ObjectOpenHashMap;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.Optional;
import java.util.TreeMap;
import java.util.UUID;

// Generates Minecraft 1.21.1 (protocol 767) packet fixtures by running Mojang's own codecs.
//
// This file contains no Mojang source, only calls into the pinned 1.21.1 server classes by
// their obfuscated names (resolved through the official 1.21.1 server mappings). Run it in
// Java 21 source-file mode so it loads separately from the signed default-package classes:
//
//   java -cp <server-1.21.1.jar + bundler libraries> Fixtures1211.java <outdir>
//
// Each fixture is one hex line: the packet id VarInt followed by the packet body, exactly as
// it is framed before length-prefixing. Framed (compressed) fixtures include the length prefix.
@SuppressWarnings({"deprecation", "unchecked", "rawtypes"})
class Fixtures1211 {
    // StreamEncoder.encode(buf, packet) on the bound ProtocolInfo codec writes id + body.
    static final TreeMap<String, String> OUT = new TreeMap<>();

    public static void main(String[] args) throws IOException {
        ab.a();  // SharedConstants.tryDetectVersion
        akt.a(); // Bootstrap.bootStrap
        var out = Path.of(args[0]);
        Files.createDirectories(out);

        var uuid = UUID.fromString("069a79f4-44e9-4726-a5be-fca90e38aaf5");
        var name = "Notch";

        // Handshake (serverbound). 767 is the 1.21.1 protocol version.
        handshake("handshake_status", new aij(767, "localhost", 25565, aii.a));
        handshake("handshake_login", new aij(767, "mc.example.com", 25565, aii.b));
        handshake("handshake_transfer", new aij(767, "mc.example.com", 25565, aii.c));
        handshake("handshake_incompatible_protocol", new aij(766, "localhost", 25565, aii.b));

        // Status.
        var version = new ajq.c("1.21.1", 767);
        var players = new ajq.b(20, 1, List.of(new GameProfile(uuid, name)));
        var motd = wz.b("A Crucible Server");
        emit("status_response", aju.d, new ajp(
            new ajq(motd, Optional.of(players), Optional.of(version), Optional.empty(), true)));
        emit("status_response_no_secure_chat", aju.d, new ajp(
            new ajq(motd, Optional.empty(), Optional.of(version), Optional.empty(), false)));

        // Login, serverbound.
        emit("login_hello", aiv.b, new aiy(name, uuid));
        var publicKey = bytes(162, 1);
        var challenge = bytes(4, 0x10);
        var sharedSecret = bytes(128, 7);
        var encryptedChallenge = bytes(128, 9);
        var keyBuf = new vw(Unpooled.buffer());
        keyBuf.a(sharedSecret);
        keyBuf.a(encryptedChallenge);
        // The only public constructors encrypt, so decode the raw secret and token instead.
        emit("login_key", aiv.b, ((yy) aiz.a).decode(keyBuf));
        emit("login_acknowledged", aiv.b, aja.a);
        emit("login_cookie_response", aiv.b,
            new abs(akr.a("crucible", "session"), bytes(5, 0x40)));
        emit("login_cookie_response_empty", aiv.b, new abs(akr.a("crucible", "session"), null));
        emit("login_custom_query_answer", aiv.b,
            new aix(7, new Answer(new byte[] {1, 2, 3, 4, 5})));
        emit("login_custom_query_answer_empty", aiv.b, new aix(7, null));

        // Login, clientbound.
        emit("login_encryption_request", aiv.d, new air("", publicKey, challenge, true));
        emit("login_encryption_request_offline", aiv.d, new air("", publicKey, challenge, false));
        emit("login_compression", aiv.d, new ais(256));
        emit("login_disconnect", aiv.d, new ait(wz.b("You are not whitelisted")));
        var unsigned = new GameProfile(uuid, name);
        emit("login_game_profile_no_properties", aiv.d, new aiq(unsigned, true));
        var withProperty = new GameProfile(uuid, name);
        withProperty.getProperties().put("textures", new Property("textures", "dGV4dHVyZXM="));
        emit("login_game_profile_unsigned_property", aiv.d, new aiq(withProperty, true));
        var signed = new GameProfile(uuid, name);
        signed.getProperties().put("textures", new Property("textures", "dGV4dHVyZXM=", "c2lnbmF0dXJl"));
        emit("login_game_profile_signed_property", aiv.d, new aiq(signed, true));
        emit("login_game_profile_not_strict", aiv.d, new aiq(unsigned, false));
        emit("login_cookie_request", aiv.d, new abp(akr.a("crucible", "session")));
        emit("login_custom_query", aiv.d,
            new aip(7, new Query(akr.a("crucible", "handshake"), new byte[] {9, 8, 7})));

        // Play (serverbound). Changed slots and the carried item are full ItemStacks in 1.21.1.
        var changedSlots = new Int2ObjectOpenHashMap<cuq>();
        changedSlots.put(0, new cuq(cut.b, 2));
        emitPacketCodec("container_click_changed_stack", 14, agx.a,
            new agx(1, 2, 0, 0, cqe.a, cuq.l, changedSlots));

        // Compressed framing, as the vanilla pipeline writes it: CompressionEncoder, then the
        // Varint21 length prefixer. Threshold 256 puts the first below and the second above it.
        var small = encodeBody(aiv.d, new aiq(unsigned, true));
        var large = encodeBody(aiv.d, new ait(wz.b("x".repeat(600))));
        frame("framed_compressed_threshold256_below", 256, small);
        frame("framed_compressed_threshold256_above", 256, large);
        // Disconnect bodies of exactly 256 and 255 bytes bracket the `size >= threshold` rule.
        frame("framed_compressed_threshold256_exactly_at", 256,
            encodeBody(aiv.d, new ait(wz.b("x".repeat(251)))));
        frame("framed_compressed_threshold256_one_below", 256,
            encodeBody(aiv.d, new ait(wz.b("x".repeat(250)))));
        frame("framed_compressed_threshold0_small", 0, small);
        frame("framed_uncompressed_login_compression", -1, encodeBody(aiv.d, new ais(256)));

        for (var entry : OUT.entrySet()) {
            Files.writeString(out.resolve(entry.getKey() + ".hex"), entry.getValue() + "\n");
        }
        System.out.println("wrote " + OUT.size() + " fixtures to " + out);
    }

    static void handshake(String name, Object packet) {
        emit(name, ail.b, packet);
    }

    @SuppressWarnings({"unchecked", "rawtypes"})
    static byte[] encodeBody(Object protocol, Object packet) {
        var buf = Unpooled.buffer();
        ((yz) ((wh) protocol).c()).encode(buf, packet);
        var result = new byte[buf.readableBytes()];
        buf.readBytes(result);
        return result;
    }

    static void emit(String name, Object protocol, Object packet) {
        OUT.put(name, hex(encodeBody(protocol, packet)));
    }

    @SuppressWarnings({"unchecked", "rawtypes"})
    static void emitPacketCodec(String name, int packetId, Object codec, Object packet) {
        var registryAccess = ka.a(lt.aA).d();
        var buf = new wk(Unpooled.buffer(), registryAccess);
        ((yx) codec).encode(buf, packet);
        var body = new byte[buf.readableBytes()];
        buf.readBytes(body);
        var result = new byte[body.length + 1];
        result[0] = (byte) packetId;
        System.arraycopy(body, 0, result, 1, body.length);
        OUT.put(name, hex(result));
    }

    static void frame(String name, int threshold, byte[] body) {
        var channel = new EmbeddedChannel();
        channel.pipeline().addLast(new wt()); // Varint21LengthFieldPrepender
        if (threshold >= 0) {
            channel.pipeline().addLast(new vs(threshold)); // CompressionEncoder
        }
        channel.writeOutbound(Unpooled.wrappedBuffer(body));
        ByteBuf framed = channel.readOutbound();
        var bytes = new byte[framed.readableBytes()];
        framed.readBytes(bytes);
        OUT.put(name, hex(bytes));
    }

    static byte[] bytes(int length, int seed) {
        var result = new byte[length];
        for (var i = 0; i < length; i++) {
            result[i] = (byte) (seed + i);
        }
        return result;
    }

    static String hex(byte[] bytes) {
        var builder = new StringBuilder();
        for (var b : bytes) {
            builder.append(String.format("%02x", b));
        }
        return builder.toString();
    }

    record Query(akr id, byte[] data) implements ajc {
        public akr a() {
            return id;
        }

        public void a(vw buf) {
            buf.writeBytes(data);
        }
    }

    record Answer(byte[] data) implements ajb {
        public void a(vw buf) {
            buf.writeBytes(data);
        }
    }
}
