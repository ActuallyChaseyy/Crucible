import com.google.gson.Gson;
import com.google.gson.JsonArray;
import com.google.gson.JsonObject;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.LinkedHashMap;
import java.util.Locale;
import java.util.Map;

// Names below are from the pinned 1.21.1 server jar (obfuscated). Run in Java 21
// source-file mode, like Extract1211, from the extracted bundler's classpath.
/** Extracts EntityType runtime values absent from the 1.21.1 reports. */
class Entity1211 {
    public static void main(String[] args) throws IOException {
        ab.a();
        akt.a();
        var result = new LinkedHashMap<String, JsonObject>();
        for (var holder : lt.f.i().toList()) {
            var type = holder.a();
            var value = new JsonObject();
            value.addProperty("id", lt.f.a(type));
            value.addProperty("saveable", type.b());
            value.addProperty("summonable", type.c());
            value.addProperty("fire_immune", type.d());
            value.addProperty("can_spawn_far_from_player", type.e());
            value.addProperty("category", type.f().a().toUpperCase(Locale.ROOT));
            var dimensions = new JsonArray();
            var size = type.n(); // EntityType.getDimensions
            dimensions.add(size.a());
            dimensions.add(size.b());
            value.add("dimension", dimensions);
            value.addProperty("eye_height", size.c());
            value.addProperty("client_tracking_range", type.o());
            value.addProperty("update_interval", type.p());
            value.addProperty("track_deltas", type.q());
            result.put(typeName(type), value);
        }
        Files.writeString(Path.of(args[0]).resolve("entity_runtime.json"),
            new Gson().toJson(result));
    }

    private static String typeName(Object type) {
        return bsx.a((bsx<?>) type).a();
    }
}
