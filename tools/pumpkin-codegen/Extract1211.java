import com.google.gson.Gson;
import java.io.ByteArrayOutputStream;
import java.io.DataOutputStream;
import java.io.IOException;
import java.io.UncheckedIOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Base64;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;

// Names below are from the pinned 1.21.1 server mappings. Run in Java 21 source-file
// mode so this class loads separately from Mojang's signed default-package classes.
class Extract1211 {
    public static void main(String[] args) throws IOException {
        ab.a();  // SharedConstants.tryDetectVersion
        akt.a(); // Bootstrap.bootStrap
        var output = Path.of(args[0]);
        var gson = new Gson();
        Files.writeString(output.resolve("synced_registries.json"), gson.toJson(registries()));
        Files.writeString(output.resolve("brewing.json"), gson.toJson(brewing()));
        Files.writeString(output.resolve("potion.json"), gson.toJson(potions()));
    }

    static Map<String, Map<String, String>> registries() {
        var result = new LinkedHashMap<String, Map<String, String>>();
        var layers = ala.a(); // RegistryLayer.createRegistryAccess
        try (var resources = new atx(ass.b, List.of(ats.b()))) {
            // Load WORLDGEN_REGISTRIES from the built-in server data pack.
            var worldgen = akm.a(resources, layers.a(), akm.a);
            var access = layers.a(ala.b, worldgen).a();
            var ops = akp.a(up.a, access);
            // RegistrySynchronization.packRegistries with no client-known packs.
            kd.a(ops, worldgen, Set.of(), (key, entries) -> {
                var encoded = new LinkedHashMap<String, String>();
                for (var entry : entries) {
                    var bytes = new ByteArrayOutputStream();
                    try {
                        uo.a(entry.b().orElseThrow(), new DataOutputStream(bytes)); // NbtIo.writeAnyTag
                    } catch (IOException e) {
                        throw new UncheckedIOException(e);
                    }
                    encoded.put(entry.a().a(), Base64.getEncoder().encodeToString(bytes.toByteArray()));
                }
                result.put(key.a().a(), encoded);
            });
        }
        return result;
    }

    record Recipe(String fromItem, String fromPotion, String ingredient, String toItem, String toPotion) {}

    record Effect(String id, int duration, int amplifier, boolean ambient,
                  boolean show_particles, boolean show_icon) {}

    record Potion(int id, List<Effect> effects) {}

    static Map<String, Potion> potions() {
        var result = new LinkedHashMap<String, Potion>();
        for (var holder : lt.h.i().toList()) {
            var name = holder.h().a().a();
            var effects = new ArrayList<Effect>();
            for (var effect : holder.a().a()) {
                var effectId = "minecraft:" + effect.c().e().orElseThrow().a().a();
                effects.add(new Effect(effectId, effect.d(), effect.e(), effect.f(),
                    effect.g(), effect.h()));
            }
            result.put(name, new Potion(lt.h.a(holder.a()), effects));
        }
        return result;
    }

    static List<Recipe> brewing() {
        var brewing = cwt.a(cpn.f); // PotionBrewing.bootstrap(FeatureFlags.VANILLA_SET)
        var ingredients = new ArrayList<cuq>();
        for (var item : lt.g) {
            var stack = new cuq(item);
            if (brewing.a(stack)) ingredients.add(stack);
        }
        var recipes = new ArrayList<Recipe>();
        for (var container : List.of(cut.sk, cut.vo, cut.vr)) {
            for (var potion : lt.h.i().toList()) {
                var input = cwu.a(container, potion);
                for (var ingredient : ingredients) {
                    // PotionBrewing.mix takes the reverse argument order from hasMix.
                    if (!brewing.a(input, ingredient)) continue;
                    var output = brewing.d(ingredient, input);
                    var target = output.a(kq.G).e().orElseThrow().e().orElseThrow();
                    recipes.add(new Recipe(lt.g.b(container).a(), potion.h().a().a(),
                        lt.g.b(ingredient.g()).a(), lt.g.b(output.g()).a(), target.a().a()));
                }
            }
        }
        return recipes;
    }
}
