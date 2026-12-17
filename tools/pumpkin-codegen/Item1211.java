import com.google.gson.Gson;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.LinkedHashMap;

// Extracts item properties that are deliberately absent from Mojang's item
// report. Names and remainder items come from registered Item instances.
class Item1211 {
    public static void main(String[] args) throws IOException {
        ab.a();
        akt.a();
        var output = Path.of(args[0]);
        var result = new LinkedHashMap<String, RuntimeItem>();
        for (var item : lt.g) {
            var name = namespaced(lt.g.b(item).a());
            var remainder = item.u();
            result.put(name, new RuntimeItem(
                item.a(), remainder == null ? null : namespaced(lt.g.b(remainder).a())));
        }
        Files.writeString(output.resolve("item_runtime.json"), new Gson().toJson(result));
    }

    static String namespaced(String name) {
        return name.indexOf(':') >= 0 ? name : "minecraft:" + name;
    }

    record RuntimeItem(String description_id, String crafting_remainder) {}
}
