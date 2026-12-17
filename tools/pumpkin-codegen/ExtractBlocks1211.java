import com.google.gson.Gson;
import com.google.gson.GsonBuilder;
import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.mojang.serialization.Codec;
import com.mojang.serialization.JsonOps;
import java.lang.reflect.Field;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Collection;
import java.util.HashMap;
import java.util.IdentityHashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;

/**
 * Extracts the block data that Mojang's block report lacks (shapes, flags, hardness, sound types,
 * block-entity ownership, fire odds, experience and so on) from the pinned 1.21.1 server.
 *
 * <p>Usage: {@code java -cp <server+libraries> ExtractBlocks1211.java <server_mappings.txt> <output.json>}.
 *
 * <p>The 1.21.1 server jar is obfuscated, so every class, field and method is resolved through
 * Mojang's official ProGuard mapping file (verified and cached by the Python driver; it is never
 * committed). A name that is missing from the mapping aborts the run instead of falling back.
 */
class ExtractBlocks1211 {
    // ---------------------------------------------------------------- mappings

    record Member(String name, String obf, String returnType, List<String> params) {}

    static final Map<String, String> CLASSES = new HashMap<>();
    static final Map<String, List<Member>> FIELDS = new HashMap<>();
    static final Map<String, List<Member>> METHODS = new HashMap<>();

    static void loadMappings(Path file) throws Exception {
        String current = null;
        for (String line : Files.readAllLines(file)) {
            if (line.isEmpty() || line.startsWith("#")) continue;
            if (!line.startsWith(" ")) {
                String[] parts = line.substring(0, line.length() - 1).split(" -> ");
                current = parts[0];
                CLASSES.put(current, parts[1]);
                FIELDS.put(current, new ArrayList<>());
                METHODS.put(current, new ArrayList<>());
                continue;
            }
            String text = line.strip();
            if (text.startsWith("#")) continue;
            String[] sides = text.split(" -> ");
            String left = sides[0].replaceFirst("^\\d+:\\d+:", "");
            int open = left.indexOf('(');
            if (open < 0) {
                int space = left.lastIndexOf(' ');
                FIELDS.get(current).add(new Member(left.substring(space + 1), sides[1], left.substring(0, space), List.of()));
            } else {
                String head = left.substring(0, open);
                int space = head.lastIndexOf(' ');
                String paramText = left.substring(open + 1, left.length() - 1);
                List<String> params = paramText.isEmpty() ? List.of() : List.of(paramText.split(","));
                METHODS.get(current).add(new Member(head.substring(space + 1), sides[1], head.substring(0, space), params));
            }
        }
    }

    static String qualify(String shortName) {
        // The mapping uses fully qualified Mojang names; callers pass the net.minecraft suffix.
        return shortName.contains(".") && !shortName.startsWith("net.") ? "net.minecraft." + shortName : shortName;
    }

    static Class<?> cls(String mojang) throws Exception {
        String full = qualify(mojang);
        String obf = CLASSES.get(full);
        if (obf == null) throw new IllegalStateException("Class missing from mappings: " + full);
        return Class.forName(obf);
    }

    static Class<?> typeOf(String name) throws Exception {
        if (name.endsWith("[]")) return typeOf(name.substring(0, name.length() - 2)).arrayType();
        return switch (name) {
            case "int" -> int.class;
            case "long" -> long.class;
            case "boolean" -> boolean.class;
            case "float" -> float.class;
            case "double" -> double.class;
            case "byte" -> byte.class;
            case "short" -> short.class;
            case "char" -> char.class;
            case "void" -> void.class;
            default -> CLASSES.containsKey(name) ? cls(name) : Class.forName(name);
        };
    }

    static Field field(String owner, String name) throws Exception {
        String full = qualify(owner);
        for (Member member : FIELDS.get(full)) {
            if (member.name().equals(name)) {
                Field field = cls(full).getDeclaredField(member.obf());
                field.setAccessible(true);
                return field;
            }
        }
        throw new NoSuchFieldException(full + "." + name);
    }

    static Object sf(String owner, String name) throws Exception {
        return field(owner, name).get(null);
    }

    static Object gf(Object receiver, String owner, String name) throws Exception {
        return field(owner, name).get(receiver);
    }

    static Object call(String owner, String name, Object receiver, Object... args) throws Exception {
        String full = qualify(owner);
        Exception last = null;
        for (Member member : METHODS.get(full)) {
            if (!member.name().equals(name) || member.params().size() != args.length) continue;
            Class<?>[] types = new Class<?>[args.length];
            boolean compatible = true;
            for (int i = 0; i < args.length; i++) {
                types[i] = typeOf(member.params().get(i));
                if (args[i] != null && !wrap(types[i]).isInstance(args[i])) compatible = false;
            }
            if (!compatible) continue;
            try {
                Method method = cls(full).getDeclaredMethod(member.obf(), types);
                method.setAccessible(true);
                return method.invoke(receiver, args);
            } catch (InvocationTargetException e) {
                throw new IllegalStateException(full + "." + name + " threw " + e.getCause(), e.getCause());
            } catch (NoSuchMethodException e) {
                last = e;
            }
        }
        throw new NoSuchMethodException(full + "." + name + "/" + args.length + (last == null ? "" : " " + last));
    }

    static Class<?> wrap(Class<?> type) {
        if (!type.isPrimitive()) return type;
        if (type == int.class) return Integer.class;
        if (type == long.class) return Long.class;
        if (type == boolean.class) return Boolean.class;
        if (type == float.class) return Float.class;
        if (type == double.class) return Double.class;
        if (type == byte.class) return Byte.class;
        if (type == short.class) return Short.class;
        if (type == char.class) return Character.class;
        return type;
    }

    // ---------------------------------------------------------------- constants

    static final String BLOCK = "net.minecraft.world.level.block.Block";
    static final String BEHAVIOUR = "net.minecraft.world.level.block.state.BlockBehaviour";
    static final String STATE_BASE = BEHAVIOUR + "$BlockStateBase";
    static final String PROPERTIES = BEHAVIOUR + "$Properties";
    static final String BUILTIN = "net.minecraft.core.registries.BuiltInRegistries";
    static final String REGISTRY = "net.minecraft.core.Registry";
    static final String SOUND_TYPE = "net.minecraft.world.level.block.SoundType";
    static final String VOXEL = "net.minecraft.world.phys.shapes.VoxelShape";
    static final String ENTITY_TYPE = "net.minecraft.world.entity.EntityType";
    static final String DIRECTION = "net.minecraft.core.Direction";
    static final String SUPPORT = "net.minecraft.world.level.block.SupportType";

    static final JsonArray GAPS = new JsonArray();

    static void gap(String block, String field, String reason) {
        JsonObject gap = new JsonObject();
        gap.addProperty("block", block);
        gap.addProperty("field", field);
        gap.addProperty("reason", reason);
        GAPS.add(gap);
    }

    /** Set when a probed predicate touches its BlockGetter, i.e. depends on world data. */
    static boolean getterTouched;

    static Object recordingGetter() throws Exception {
        Class<?> getter = cls("net.minecraft.world.level.BlockGetter");
        return java.lang.reflect.Proxy.newProxyInstance(getter.getClassLoader(), new Class<?>[] {getter}, (proxy, method, arguments) -> {
            getterTouched = true;
            Class<?> type = method.getReturnType();
            if (type == boolean.class) return false;
            if (type == int.class) return 0;
            if (type == long.class) return 0L;
            if (type == float.class) return 0f;
            if (type == double.class) return 0d;
            return null;
        });
    }

    static Object level;
    static Object origin;
    static Object collisionContext;

    // ---------------------------------------------------------------- helpers

    static String location(Object resourceLocation) {
        return resourceLocation.toString();
    }

    static String stripNamespace(String location) {
        return location.startsWith("minecraft:") ? location.substring("minecraft:".length()) : location;
    }

    static boolean bool(Object value) {
        return (Boolean) value;
    }

    static JsonArray boxes(Object shape) throws Exception {
        JsonArray result = new JsonArray();
        for (Object box : (List<?>) call(VOXEL, "toAabbs", shape)) {
            JsonArray values = new JsonArray();
            for (String name : new String[] {"minX", "minY", "minZ", "maxX", "maxY", "maxZ"})
                values.add(((Number) gf(box, "net.minecraft.world.phys.AABB", name)).doubleValue());
            result.add(values);
        }
        return result;
    }

    static boolean isFullBox(JsonArray boxes) {
        if (boxes.size() != 1) return false;
        JsonArray box = boxes.get(0).getAsJsonArray();
        double[] full = {0, 0, 0, 1, 1, 1};
        for (int i = 0; i < 6; i++) if (box.get(i).getAsDouble() != full[i]) return false;
        return true;
    }

    static final Map<Object, String> SOUND_TYPE_NAMES = new IdentityHashMap<>();
    static final Map<Object, String> PROPERTY_NAMES = new IdentityHashMap<>();

    static void indexStatics() throws Exception {
        for (Member member : FIELDS.get(SOUND_TYPE)) {
            Field field = field(SOUND_TYPE, member.name());
            if (Modifier.isStatic(field.getModifiers()) && field.getType() == cls(SOUND_TYPE)) {
                // Two names for one instance would be ambiguous, so keep the first and require none.
                SOUND_TYPE_NAMES.putIfAbsent(field.get(null), member.name().toLowerCase());
            }
        }
        String props = "net.minecraft.world.level.block.state.properties.BlockStateProperties";
        Class<?> property = cls("net.minecraft.world.level.block.state.properties.Property");
        for (Member member : FIELDS.get(props)) {
            Field field = field(props, member.name());
            if (Modifier.isStatic(field.getModifiers()) && property.isAssignableFrom(field.getType())) {
                PROPERTY_NAMES.putIfAbsent(field.get(null), member.name().toLowerCase());
            }
        }
    }

    static JsonObject soundType(Object type) throws Exception {
        String name = SOUND_TYPE_NAMES.get(type);
        if (name == null) throw new IllegalStateException("SoundType is not a SoundType constant");
        JsonObject result = new JsonObject();
        result.addProperty("name", "minecraft:" + name);
        result.addProperty("volume", ((Number) gf(type, SOUND_TYPE, "volume")).floatValue());
        result.addProperty("pitch", ((Number) gf(type, SOUND_TYPE, "pitch")).floatValue());
        for (String key : new String[] {"breakSound", "stepSound", "placeSound", "hitSound", "fallSound"}) {
            Object event = gf(type, SOUND_TYPE, key);
            String snake = key.replace("Sound", "_sound");
            Object id = gf(event, "net.minecraft.sounds.SoundEvent", "location");
            result.addProperty(snake, stripNamespace(location(id)));
        }
        return result;
    }

    static JsonObject property(Object property) throws Exception {
        String propertyClass = "net.minecraft.world.level.block.state.properties.Property";
        String enumName = PROPERTY_NAMES.get(property);
        if (enumName == null) throw new IllegalStateException("Property is not a BlockStateProperties constant");
        JsonObject result = new JsonObject();
        result.addProperty("enum_name", enumName);
        result.addProperty("name", (String) call(propertyClass, "getName", property));
        Collection<?> values = (Collection<?>) call(propertyClass, "getPossibleValues", property);
        JsonArray names = new JsonArray();
        for (Object value : values) names.add((String) call(propertyClass, "getName", property, value));
        result.add("values", names);
        Class<?> type = property.getClass();
        if (cls("net.minecraft.world.level.block.state.properties.BooleanProperty").isAssignableFrom(type)) {
            result.addProperty("type", "boolean");
        } else if (cls("net.minecraft.world.level.block.state.properties.IntegerProperty").isAssignableFrom(type)) {
            result.addProperty("type", "int");
            String integer = "net.minecraft.world.level.block.state.properties.IntegerProperty";
            result.addProperty("min", ((Number) gf(property, integer, "min")).intValue());
            result.addProperty("max", ((Number) gf(property, integer, "max")).intValue());
        } else if (cls("net.minecraft.world.level.block.state.properties.EnumProperty").isAssignableFrom(type)) {
            result.addProperty("type", "enum");
        } else {
            throw new IllegalStateException("Unsupported property type: " + type);
        }
        return result;
    }

    static final String[] DIRECTIONS = {"DOWN", "UP", "NORTH", "SOUTH", "WEST", "EAST"};

    static int sideFlags(Object state) throws Exception {
        int flags = 0;
        Object full = sf(SUPPORT, "FULL");
        Object center = sf(SUPPORT, "CENTER");
        for (int i = 0; i < 6; i++) {
            Object direction = sf(DIRECTION, DIRECTIONS[i]);
            if (bool(call(STATE_BASE, "isFaceSturdy", state, level, origin, direction, full))) flags |= 1 << i;
        }
        if (bool(call(STATE_BASE, "isFaceSturdy", state, level, origin, sf(DIRECTION, "DOWN"), center))) flags |= 1 << 6;
        if (bool(call(STATE_BASE, "isFaceSturdy", state, level, origin, sf(DIRECTION, "UP"), center))) flags |= 1 << 7;
        return flags;
    }

    /** Bit layout matches pumpkin-data's block_state.rs; bit 14 (waterlogged) is added by codegen. */
    static int stateFlags(Object state) throws Exception {
        int flags = 0;
        if (bool(call(STATE_BASE, "isAir", state))) flags |= 1;
        if (bool(call(STATE_BASE, "ignitedByLava", state))) flags |= 1 << 1;
        if (bool(call(STATE_BASE, "requiresCorrectToolForDrops", state))) flags |= 1 << 2;
        if (bool(call(STATE_BASE, "propagatesSkylightDown", state, level, origin))) flags |= 1 << 3;
        if (bool(call(STATE_BASE, "canBeReplaced", state))) flags |= 1 << 4;
        Object fluid = call(STATE_BASE, "getFluidState", state);
        if (!bool(call("net.minecraft.world.level.material.FluidState", "isEmpty", fluid))) flags |= 1 << 5;
        if (bool(call(STATE_BASE, "isSolid", state))) flags |= 1 << 6;
        if (bool(call(STATE_BASE, "isCollisionShapeFullBlock", state, level, origin))) flags |= 1 << 7;
        if (bool(call(STATE_BASE, "isRedstoneConductor", state, level, origin))) flags |= 1 << 8;
        if (bool(call(STATE_BASE, "isRandomlyTicking", state))) flags |= 1 << 9;
        if (bool(call(STATE_BASE, "isSolidRender", state, level, origin))) flags |= 1 << 10;
        if (bool(call(STATE_BASE, "canOcclude", state))) flags |= 1 << 11;
        if (bool(call(STATE_BASE, "hasAnalogOutputSignal", state))) flags |= 1 << 12;
        if (bool(call(STATE_BASE, "useShapeForLightOcclusion", state))) flags |= 1 << 13;
        return flags;
    }

    static JsonObject state(Object state, Object blockSound) throws Exception {
        JsonObject result = new JsonObject();
        result.addProperty("id", ((Number) call(BLOCK, "getId", null, state)).intValue());
        result.addProperty("state_flags", stateFlags(state));
        result.addProperty("side_flags", sideFlags(state));
        result.addProperty("luminance", ((Number) call(STATE_BASE, "getLightEmission", state)).intValue());
        result.addProperty("opacity", ((Number) call(STATE_BASE, "getLightBlock", state, level, origin)).intValue());
        result.add("collision_shapes", boxes(call(STATE_BASE, "getCollisionShape", state, level, origin, collisionContext)));
        result.add("outline_shapes", boxes(call(STATE_BASE, "getShape", state, level, origin, collisionContext)));
        result.add("visual_shapes", boxes(call(STATE_BASE, "getVisualShape", state, level, origin, collisionContext)));
        Object sound = call(STATE_BASE, "getSoundType", state);
        if (sound != blockSound) {
            // A silent state under an audible block cannot be expressed by omission.
            if (sound == sf(SOUND_TYPE, "EMPTY")) throw new IllegalStateException("Silent state of an audible block");
            result.add("sound_type", soundType(sound));
        }
        return result;
    }

    // Probing replaces reading the lambdas, which are anonymous classes.
    static Object[] probeEntities() throws Exception {
        String[] names = {"OCELOT", "PARROT", "POLAR_BEAR", "ZOMBIE", "ZOMBIFIED_PIGLIN", "PIG", "CREEPER"};
        Object[] types = new Object[names.length];
        for (int i = 0; i < names.length; i++) types[i] = sf(ENTITY_TYPE, names[i]);
        return types;
    }

    static String spawnFloor(String name, Object block, Object defaultState, Object defaultClass) throws Exception {
        Object properties = gf(block, BEHAVIOUR, "properties");
        Object predicate = gf(properties, PROPERTIES, "isValidSpawn");
        if (predicate.getClass() == defaultClass) return null;
        String test = BEHAVIOUR + "$StateArgumentPredicate";
        Object[] types = probeEntities();
        boolean[] result = new boolean[types.length];
        Object getter = recordingGetter();
        getterTouched = false;
        for (int i = 0; i < types.length; i++) result[i] = bool(call(test, "test", predicate, defaultState, getter, origin, types[i]));
        if (getterTouched) {
            gap(name, "spawn_floor_predicate", "isValidSpawn reads the world");
            return null;
        }
        // Order: OCELOT, PARROT, POLAR_BEAR, ZOMBIE, ZOMBIFIED_PIGLIN, PIG, CREEPER.
        boolean[] never = {false, false, false, false, false, false, false};
        boolean[] always = {true, true, true, true, true, true, true};
        boolean[] ocelotOrParrot = {true, true, false, false, false, false, false};
        boolean[] polarBear = {false, false, true, false, false, false, false};
        boolean[] fireImmune = {false, false, false, false, true, false, false};
        if (java.util.Arrays.equals(result, never)) return "never";
        if (java.util.Arrays.equals(result, always)) return "always";
        if (java.util.Arrays.equals(result, ocelotOrParrot)) return "ocelot_or_parrot";
        if (java.util.Arrays.equals(result, polarBear)) return "polar_bear";
        if (java.util.Arrays.equals(result, fireImmune)) return "fire_immune";
        gap(name, "spawn_floor_predicate", "unclassified isValidSpawn result " + java.util.Arrays.toString(result));
        return null;
    }

    static String suffocation(String name, Object block, Object states, Object defaultClass) throws Exception {
        Object properties = gf(block, BEHAVIOUR, "properties");
        Object predicate = gf(properties, PROPERTIES, "isSuffocating");
        if (predicate.getClass() == defaultClass) return null;
        String test = BEHAVIOUR + "$StatePredicate";
        Boolean seen = null;
        Object getter = recordingGetter();
        getterTouched = false;
        for (Object state : (Iterable<?>) states) {
            boolean value = bool(call(test, "test", predicate, state, getter, origin));
            if (getterTouched) {
                gap(name, "suffocation_predicate", "isSuffocating reads the world");
                return null;
            }
            if (seen != null && seen != value) {
                // Pumpkin's schema has only never/always; keep the gap visible instead of guessing.
                gap(name, "suffocation_predicate", "depends on the block state");
                return null;
            }
            seen = value;
        }
        return seen ? "always" : "never";
    }

    static JsonObject shapeOffset(Object block, Object state) throws Exception {
        if (!bool(call(STATE_BASE, "hasOffsetFunction", state))) return null;
        Object offset = call(STATE_BASE, "getOffset", state, level, origin);
        double y = ((Number) gf(offset, "net.minecraft.world.phys.Vec3", "y")).doubleValue();
        JsonObject result = new JsonObject();
        result.addProperty("type", y != 0.0 ? "xyz" : "xz");
        result.addProperty("max_horizontal", ((Number) call(BEHAVIOUR, "getMaxHorizontalOffset", block)).floatValue());
        result.addProperty("max_vertical", ((Number) call(BEHAVIOUR, "getMaxVerticalOffset", block)).floatValue());
        return result;
    }

    static JsonElement experience(Object block) throws Exception {
        Object provider;
        if (cls("net.minecraft.world.level.block.DropExperienceBlock").isInstance(block)) {
            provider = gf(block, "net.minecraft.world.level.block.DropExperienceBlock", "xpRange");
        } else if (cls("net.minecraft.world.level.block.RedStoneOreBlock").isInstance(block)) {
            // RedStoneOreBlock.spawnAfterBreak hard-codes UniformInt.of(1, 5) (checked in the 1.21.1 bytecode).
            provider = call("net.minecraft.util.valueproviders.UniformInt", "of", null, 1, 5);
        } else {
            return null;
        }
        @SuppressWarnings("unchecked")
        Codec<Object> codec = (Codec<Object>) sf("net.minecraft.util.valueproviders.IntProvider", "CODEC");
        JsonObject wrapper = new JsonObject();
        wrapper.add("experience", codec.encodeStart(JsonOps.INSTANCE, provider).getOrThrow());
        return wrapper;
    }

    // ---------------------------------------------------------------- main

    public static void main(String[] args) throws Exception {
        loadMappings(Path.of(args[0]));
        call("net.minecraft.SharedConstants", "tryDetectVersion", null);
        call("net.minecraft.server.Bootstrap", "bootStrap", null);
        level = sf("net.minecraft.world.level.EmptyBlockGetter", "INSTANCE");
        origin = sf("net.minecraft.core.BlockPos", "ZERO");
        collisionContext = call("net.minecraft.world.phys.shapes.CollisionContext", "empty", null);
        indexStatics();

        Object blocks = sf(BUILTIN, "BLOCK");
        Object items = sf(BUILTIN, "ITEM");
        Object blockEntityTypes = sf(BUILTIN, "BLOCK_ENTITY_TYPE");
        Object air = sf("net.minecraft.world.level.block.Blocks", "AIR");
        Object airItem = call(BLOCK, "asItem", air);

        // Block entity types by registry order; a block must belong to at most one type.
        JsonArray blockEntityNames = new JsonArray();
        Map<Object, Integer> blockEntityOf = new IdentityHashMap<>();
        for (Object type : (Iterable<?>) blockEntityTypes) {
            int id = ((Number) call(REGISTRY, "getId", blockEntityTypes, type)).intValue();
            blockEntityNames.add(stripNamespace(location(call(REGISTRY, "getKey", blockEntityTypes, type))));
            for (Object valid : (Set<?>) gf(type, "net.minecraft.world.level.block.entity.BlockEntityType", "validBlocks")) {
                Integer previous = blockEntityOf.put(valid, id);
                if (previous != null) throw new IllegalStateException("Block belongs to two block entity types: " + valid);
            }
        }

        // Fire odds come from the FIRE block instance's maps (Blocks.FIRE after bootstrap).
        Object fire = sf("net.minecraft.world.level.block.Blocks", "FIRE");
        @SuppressWarnings("unchecked")
        Map<Object, Integer> igniteOdds = (Map<Object, Integer>) gf(fire, "net.minecraft.world.level.block.FireBlock", "igniteOdds");
        @SuppressWarnings("unchecked")
        Map<Object, Integer> burnOdds = (Map<Object, Integer>) gf(fire, "net.minecraft.world.level.block.FireBlock", "burnOdds");

        Object defaultProperties = call(PROPERTIES, "of", null);
        Object defaultSpawnClass = gf(defaultProperties, PROPERTIES, "isValidSpawn").getClass();
        Object defaultSuffocationClass = gf(defaultProperties, PROPERTIES, "isSuffocating").getClass();
        Object emptyLoot = sf("net.minecraft.world.level.storage.loot.BuiltInLootTables", "EMPTY");

        JsonArray output = new JsonArray();
        for (Object block : (Iterable<?>) blocks) {
            String name = stripNamespace(location(call(REGISTRY, "getKey", blocks, block)));
            try {
                JsonObject value = new JsonObject();
                value.addProperty("name", name);
                value.addProperty("id", ((Number) call(REGISTRY, "getId", blocks, block)).intValue());
                Object item = call(BLOCK, "asItem", block);
                value.addProperty("item_id", item == airItem && block != air ? 0 : ((Number) call(REGISTRY, "getId", items, item)).intValue());
                Object defaultState = call(BLOCK, "defaultBlockState", block);
                value.addProperty("hardness", ((Number) gf(defaultState, STATE_BASE, "destroySpeed")).floatValue());
                value.addProperty("blast_resistance", ((Number) call(BLOCK, "getExplosionResistance", block)).floatValue());
                value.addProperty("slipperiness", ((Number) call(BLOCK, "getFriction", block)).floatValue());
                value.addProperty("velocity_multiplier", ((Number) call(BLOCK, "getSpeedFactor", block)).floatValue());
                value.addProperty("jump_velocity_multiplier", ((Number) call(BLOCK, "getJumpFactor", block)).floatValue());
                Object mapColor = call(STATE_BASE, "getMapColor", defaultState, level, origin);
                value.addProperty("map_color", ((Number) gf(mapColor, "net.minecraft.world.level.material.MapColor", "id")).intValue());
                value.addProperty("instrument", (String) call("net.minecraft.world.level.block.state.properties.NoteBlockInstrument", "getSerializedName", call(STATE_BASE, "instrument", defaultState)));
                value.addProperty("piston_behavior", ((Enum<?>) call(STATE_BASE, "getPistonPushReaction", defaultState)).name());
                Object blockSound = gf(block, BEHAVIOUR, "soundType");
                // SoundType.EMPTY (water, lava, bubble column) is silent; absence selects the silent entry.
                if (blockSound != sf(SOUND_TYPE, "EMPTY")) value.add("sound_type", soundType(blockSound));
                Object lootKey = call(BEHAVIOUR, "getLootTable", block);
                if (lootKey != emptyLoot) value.addProperty("loot_table", location(call("net.minecraft.resources.ResourceKey", "location", lootKey)));
                if (blockEntityOf.containsKey(block)) value.addProperty("block_entity_type", blockEntityOf.get(block));
                if (igniteOdds.containsKey(block)) {
                    JsonObject flammable = new JsonObject();
                    flammable.addProperty("spread_chance", igniteOdds.get(block));
                    flammable.addProperty("burn_chance", burnOdds.get(block));
                    value.add("flammable", flammable);
                }
                JsonElement experience = experience(block);
                if (experience != null) value.add("experience", experience);

                Object stateDefinition = call(BLOCK, "getStateDefinition", block);
                List<?> states = (List<?>) call("net.minecraft.world.level.block.state.StateDefinition", "getPossibleStates", stateDefinition);
                JsonObject offset = shapeOffset(block, defaultState);
                if (offset != null) value.add("shape_offset", offset);
                String spawn = spawnFloor(name, block, defaultState, defaultSpawnClass);
                if (spawn != null) value.addProperty("spawn_floor_predicate", spawn);
                String suffocate = suffocation(name, block, states, defaultSuffocationClass);
                if (suffocate != null) value.addProperty("suffocation_predicate", suffocate);

                JsonArray properties = new JsonArray();
                for (Object property : (Collection<?>) call("net.minecraft.world.level.block.state.StateDefinition", "getProperties", stateDefinition))
                    properties.add(property(property));
                value.add("properties", properties);
                value.addProperty("default_state_id", ((Number) call(BLOCK, "getId", null, defaultState)).intValue());
                JsonArray stateArray = new JsonArray();
                for (Object state : states) stateArray.add(state(state, blockSound));
                value.add("states", stateArray);
                output.add(value);
            } catch (Exception e) {
                throw new IllegalStateException("Cannot extract minecraft:" + name, e);
            }
        }
        JsonObject root = new JsonObject();
        root.addProperty("version", "1.21.1");
        root.add("block_entity_types", blockEntityNames);
        root.add("gaps", GAPS);
        root.add("blocks", output);
        Files.writeString(Path.of(args[1]), new GsonBuilder().serializeSpecialFloatingPointValues().create().toJson(root));
    }
}
