// Name the code that picks the frame of an animated item: the Classic Client's animdata.mul table, item
// animation tick, animation list, frame picture and picking (client.exe 7.0.102.3), the Enhanced Client's tile
// animation component and its list (UOSA.exe 4.0.102.3), and the Kingdom Reborn counterparts (UOKR.exe 2.58.0.6).
// Address-based: one entry set per tested file, selected by SHA-256; any other program is refused. Every
// address is verified with the stated checks first; a failed check is reported, not named.
// Findings: results/*.md.
// @category ECResearch
import ghidra.app.script.GhidraScript;
import ghidra.program.model.address.Address;
import ghidra.program.model.data.StringDataInstance;
import ghidra.program.model.listing.Data;
import ghidra.program.model.listing.Function;
import ghidra.program.model.listing.FunctionTag;
import ghidra.program.model.listing.Instruction;
import ghidra.program.model.scalar.Scalar;
import ghidra.program.model.symbol.Namespace;
import ghidra.program.model.symbol.Reference;
import ghidra.program.model.symbol.SourceType;
import ghidra.program.model.symbol.Symbol;
import ghidra.program.model.symbol.SymbolTable;
import java.io.PrintWriter;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

public class NameItemAnimationCode extends GhidraScript {
    private static final String APPLY_FLAG = "--apply";
    // Script arguments are split on whitespace, so a path with spaces is passed with %20.
    private static final String ENCODED_SPACE = "%20";
    private static final String CLASSIC_7_0_103_SHA256 =
        "4d857f2f5f8bf350bc50a87ee66b2236bfa480e712e9546c740ff04f9106690a";
    private static final String UOSA_SHA256 = "5a5e9dc536c836d1bf10b6f86bb88f61a6ae078f519d4060d3bc47aecbebad50";
    private static final String UOKR_SHA256 = "1b802e5c00f3bf89a771778b9c6c57406be0703808eeb4cd983e2f5baa348a43";
    private static final String TAG = "UO_ITEM_ANIMATION";
    private static final String TAG_COMMENT = "Animated items: animdata.mul or AnimationDefinition frames over time";
    private static final String COMMENT_PREFIX = "NameItemAnimationCode: ";
    private static final String PROBABLE = " (probable)";
    private static final int HEX_RADIX = 16;

    private static final String CLASSIC = "UOClassicItemAnim";
    private static final String TILE = "UOObjectComponentAnimationTile";
    private static final String LIST = "UOAnimatedComponents";
    private static final String OBJECT = "UOObject";

    // Checks: "calls:ADDR" (the function references ADDR: call, pointer, jump or data),
    // "calledby:ADDR" (the function at ADDR references this one), "ref:ADDR" (the data or code at ADDR
    // references this function, e.g. a vtable slot), "string:TEXT" (references a string that starts with
    // TEXT), "import:NAME" (references the external symbol NAME), "const:HEX" (an operand equals HEX).
    private record Entry(String address, String namespace, String name, boolean probable, String evidence,
            String... checks) {
    }

    private record Build(String label, String sha256, Entry[] entries) {
    }

    private static final Entry[] ENTRIES_CLASSIC_7_0_103 = {
        new Entry("005429a0", CLASSIC, "AnimData_Load", false,
            "animdata.mul: 65500 records of 0x48 bytes, interval 8 by default; a group header before"
            + " every eighth record is dropped; +0 the 64 signed frame offsets, +0x40 start index, +0x41"
            + " count, +0x42 interval, +0x43 phase",
            "string:animdata.mul", "const:47f5e0"),
        new Entry("00542ab0", CLASSIC, "AnimData_Free", false,
            "frees the animdata table",
            "calls:00a57f20", "calledby:005ff0b0"),
        new Entry("00542ac0", CLASSIC, "ItemAnimation_Tick", false,
            "adds one to the shared tick, walks the list of animated objects and gives each its next"
            + " frame offset (+0x3c) when (phase + tick) % interval is 0; hidden objects and interval 0 are"
            + " skipped",
            "calls:00a57f24", "calls:00a57f20", "calls:00afb700", "calledby:005bc160"),
        new Entry("005b1b40", CLASSIC, "CObj_GetBaseTiledataFlags", false,
            "the 64-bit tiledata flags of the object's base graphic (+0x38)",
            "calls:00afb748", "calledby:00542ac0"),
        new Entry("005b4700", CLASSIC, "CObj_Insert", false,
            "vtable +0x64 of every world object class: links the object into the world and, when bit 24"
            + " of the base graphic's tiledata flags is set, into the animation list",
            "ref:006b7d88", "calls:00afb700", "const:1000000"),
        new Entry("005b0eb0", CLASSIC, "CObj_Remove", false,
            "CObj vtable +0x50: takes the object out of the world and the animation list",
            "ref:006b7d74", "calls:00afb700"),
        new Entry("005b4cd0", CLASSIC, "CDynamicObj_Remove", false,
            "CDynamicObj vtable +0x50: takes the object out of the world and the animation list",
            "ref:006b7e24", "calls:00afb700"),
        new Entry("005aff80", CLASSIC, "CObj_Construct", false,
            "CObj constructor: sets the frame index (+0x94) to -1, then CObj_Reset",
            "calls:005afc30", "calls:006b7d24"),
        new Entry("005b00f0", CLASSIC, "CObj_AllocateStatic", false,
            "takes a CObj for a map static from a pool, or allocates a pool block; CObj_Reset does not"
            + " clear the frame index of a reused one",
            "calledby:00595240", "calls:005afc30"),
        new Entry("005afc30", CLASSIC, "CObj_Reset", false,
            "clears the shown frame offset (+0x3c), not the frame index (+0x94) or the last tick (+0x90)",
            "calledby:005aff80", "calledby:005b00f0"),
        new Entry("00595240", CLASSIC, "LoadMapStatics", true,
            "reads the statics of a map block and inserts each through vtable +0x64",
            "calls:005b00f0", "calls:0056c170"),
        new Entry("005a7e70", CLASSIC, "CreateMultiPieces", true,
            "makes a plain CObj for each piece of a multi or a custom house",
            "calls:005aff80", "calledby:005a8670", "calledby:00573180"),
        new Entry("0044aec0", CLASSIC, "CObj_IsHidden", false,
            "vtable +0x3c: 1 when the object is not drawn now; it then neither animates nor is picked",
            "ref:006b7d60"),
        new Entry("0044e1a0", CLASSIC, "CObj_AddToDisplay", false,
            "vtable +0x10: puts the object into the display grid with the sort key and box of its current"
            + " frame",
            "ref:006b7d34", "calls:0044de50"),
        new Entry("0044d510", CLASSIC, "CObj_RemoveFromDisplay", false,
            "vtable +0x14: takes the object out of the display grid",
            "ref:006b7d38"),
        new Entry("0044e2e0", CLASSIC, "CObj_UpdateBounds", false,
            "vtable +0x0c: the screen box from the width and height of the current frame's art: centred"
            + " on the cell, its bottom on the cell's bottom",
            "ref:006b7d30", "calls:005d7c00"),
        new Entry("0044e3a0", CLASSIC, "CObj_Draw", false,
            "vtable +0x08: draws the current frame's art in the box of CObj_UpdateBounds",
            "ref:006b7d2c", "calls:0044b340"),
        new Entry("005b1a80", CLASSIC, "CObj_GetFrameArt", false,
            "vtable +0xa0: the art record of art id + shown frame offset (+0x3c)",
            "ref:006b7dc4", "calls:005d7c00"),
        new Entry("005b1b20", CLASSIC, "CObj_GetFrameTiledataFlags", false,
            "vtable +0x40: the tiledata flags of base graphic + shown frame offset",
            "ref:006b7d64"),
        new Entry("005d7b90", CLASSIC, "ArtPixelAt", false,
            "the pixel of an art record at (x, y), 0 when transparent: the picking test",
            "calledby:0044fd50", "calledby:004c0da0"),
    };

    private static final Entry[] ENTRIES_UOSA = {
        new Entry("00411f80", LIST, "UpdateAll", false,
            "calls vtable +0x18 (Update) of every listed component with the frame time, capped at 0.1 s",
            "calls:00e32d00", "calls:00ca4a10", "calledby:00470180"),
        new Entry("00412000", LIST, "Add", false,
            "appends an animation component to the list",
            "calledby:0042c710", "calledby:004341c0"),
        new Entry("00412190", LIST, "Remove", false,
            "removes an animation component from the list",
            "calledby:0042c9e0", "calledby:00434470"),
        new Entry("00412130", LIST, "Clear", true,
            "empties the list",
            "calledby:00470040"),
        new Entry("0044b6a0", TILE, "Construct", false,
            "constructor, 0x94 bytes",
            "calls:00ca01ac", "calledby:005befd0"),
        new Entry("0042c9e0", TILE, "Shutdown", false,
            "vtable +0x08: leaves the component list and drops the sprites",
            "ref:00ca01b4", "calls:00412190"),
        new Entry("0042cf10", TILE, "Show", false,
            "vtable +0x20: one quad for all frames, with the texture coordinates of each frame in a table",
            "ref:00ca01cc", "calls:0042cbc0", "calls:0042d400"),
        new Entry("0042d7f0", TILE, "Hide", false,
            "vtable +0x24: takes the quad out of the scene",
            "ref:00ca01d0"),
        new Entry("0042cb00", TILE, "CurrentFrameIndex", false,
            "the frame of the current set at the component's time (+0x40)",
            "calls:00833f3d", "calledby:0042e5a0"),
        new Entry("0042cb20", TILE, "CollectFrameSprites", false,
            "one sprite descriptor per frame",
            "calledby:0042cf10"),
        new Entry("0042cbc0", TILE, "BuildSharedQuad", false,
            "one quad as wide and as high as the largest frame",
            "calls:0045a080", "calledby:0042cf10"),
        new Entry("0042d400", TILE, "BuildFrameTexcoords", false,
            "0x20 bytes of texture coordinates per frame; Update copies the row of the new frame",
            "calledby:0042cf10"),
        new Entry("0044ee40", OBJECT, "IsBelowCeiling", false,
            "false for an object at or above the ceiling limit, and for a roof while the limit is below"
            + " 0x80; a tile animation does not advance then",
            "calls:00dba01c", "calledby:0042e5a0"),
    };

    private static final Entry[] ENTRIES_UOKR = {
        new Entry("00569cb0", OBJECT, "CreateComponents", false,
            "the object's picture, light and effects components; an item is animated with flags1 bit 24,"
            + " or with flags2 bit 24 when the setting displayLegacyWorldArt (0x00c93b31) is on",
            "calls:00c93b31", "calls:00439c80", "const:1000000"),
        new Entry("00439c80", TILE, "Construct", false,
            "constructor, 0x58 bytes",
            "calls:00b52404", "calledby:00569cb0"),
        new Entry("00421ae0", TILE, "Initialize", false,
            "vtable +0x04: loads the AnimationDefinition, sets the time (+0x20) from it and joins the"
            + " component list; false when there is none",
            "ref:00b52408", "calls:0040e740"),
        new Entry("00421d10", TILE, "Shutdown", false,
            "vtable +0x08: leaves the component list",
            "ref:00b5240c", "calls:0040e8d0"),
        new Entry("00422ce0", TILE, "Update", false,
            "vtable +0x18 (seconds): adds the time, wraps it at the set's total (1.0 s when the total is"
            + " 0.0) and shows the node of the current frame",
            "ref:00b5241c", "calls:0049cfd0"),
        new Entry("0049cfd0", TILE, "FrameIndexAt", false,
            "the frame of a set at a time",
            "calls:0049c150", "calledby:00422ce0"),
        new Entry("0040e6c0", LIST, "UpdateAll", false,
            "calls vtable +0x18 (Update) of every listed component with the frame time, capped at the"
            + " float at 0x00b4e8fc",
            "calls:00c92ddc", "calls:00b4e8fc", "calledby:00459ae0"),
        new Entry("0040e740", LIST, "Add", false,
            "appends an animation component to the list",
            "calls:00c92ddc", "calledby:00421ae0"),
        new Entry("0040e8d0", LIST, "Remove", false,
            "removes an animation component from the list",
            "calls:00c92ddc", "calledby:00421d10"),
        new Entry("0040e850", LIST, "Clear", true,
            "empties the list",
            "calls:00c92ddc", "calledby:004599a0"),
    };

    private static final Build[] BUILDS = {
        new Build("client.exe 7.0.102.3 (Classic Client)", CLASSIC_7_0_103_SHA256, ENTRIES_CLASSIC_7_0_103),
        new Build("UOSA.exe 4.0.102.3 (Enhanced Client)", UOSA_SHA256, ENTRIES_UOSA),
        new Build("UOKR.exe 2.58.0.6 (Kingdom Reborn)", UOKR_SHA256, ENTRIES_UOKR),
    };

    private final Map<String, Integer> changes = new LinkedHashMap<>();

    @Override
    public void run() throws Exception {
        String[] args = getScriptArgs();
        if (args.length < 1 || args.length > 2 || args.length == 2 && !args[1].equals(APPLY_FLAG)) {
            throw new IllegalArgumentException("Expected OUTPUT_FILE [" + APPLY_FLAG + "]");
        }
        String sha = currentProgram.getExecutableSHA256();
        Build build = null;
        for (Build candidate : BUILDS) {
            if (sha != null && sha.equalsIgnoreCase(candidate.sha256())) {
                build = candidate;
            }
        }
        if (build == null) {
            List<String> tested = new ArrayList<>();
            for (Build candidate : BUILDS) {
                tested.add(candidate.label() + " " + candidate.sha256());
            }
            throw new IllegalStateException("NameItemAnimationCode names fixed addresses of the tested files (SHA-256 "
                + String.join(", ", tested) + "); " + currentProgram.getName() + " has SHA-256 " + sha
                + ". Nothing done.");
        }
        boolean apply = args.length == 2;
        String outputPath = args[0].replace(ENCODED_SPACE, " ");
        // Created before any change, so an existing output file stops the run unchanged.
        try (PrintWriter output = new PrintWriter(Files.newBufferedWriter(Path.of(outputPath),
                StandardOpenOption.CREATE_NEW))) {
            if (apply) {
                ensureTag();
            }
            List<String> rows = new ArrayList<>();
            for (Entry entry : build.entries()) {
                rows.add(process(entry, apply));
            }
            output.println("# Item animation names");
            output.println();
            output.println("Program: `" + currentProgram.getName() + "` (tested file " + build.label()
                + "), SHA-256 `" + sha + "`.");
            output.println();
            output.println("Mode: " + (apply ? "`--apply` (changes: " + (changes.isEmpty() ? "none" : changes) + ")"
                : "report only") + ".");
            output.println();
            output.println("| Address | Name | Checks | Result |");
            output.println("|---|---|---|---|");
            rows.forEach(output::println);
        }
        println("Wrote " + outputPath + (apply ? " (changes: " + (changes.isEmpty() ? "none" : changes) + ")" : ""));
    }

    private void ensureTag() {
        if (currentProgram.getFunctionManager().getFunctionTagManager().getFunctionTag(TAG) == null) {
            currentProgram.getFunctionManager().getFunctionTagManager().createFunctionTag(TAG, TAG_COMMENT);
            count("tag created");
        }
    }

    private Namespace namespace(String name) throws Exception {
        SymbolTable symbols = currentProgram.getSymbolTable();
        Namespace namespace = symbols.getNamespace(name, currentProgram.getGlobalNamespace());
        return namespace != null ? namespace
            : symbols.createNameSpace(currentProgram.getGlobalNamespace(), name, SourceType.ANALYSIS);
    }

    // Sets or refreshes our plate comment; "" when nothing is to do.
    private String plate(Address address, String comment, boolean apply) {
        String plate = getPlateComment(address);
        if (plate == null || plate.isBlank()) {
            if (apply) {
                setPlateComment(address, comment);
                count("plate comments set");
            }
            return apply ? "comment set" : "would set comment";
        }
        if (plate.startsWith(COMMENT_PREFIX) && !plate.equals(comment)) {
            // Our own comment from an earlier run with older evidence.
            if (apply) {
                setPlateComment(address, comment);
                count("plate comments refreshed");
            }
            return apply ? "comment refreshed" : "would refresh comment";
        }
        if (!plate.startsWith(COMMENT_PREFIX)) {
            return "plate comment from another source left alone";
        }
        return "";
    }

    private String process(Entry entry, boolean apply) throws Exception {
        Address address = toAddr(Long.parseLong(entry.address(), HEX_RADIX));
        String qualified = entry.namespace() + Namespace.DELIMITER + entry.name();
        String row = "| `0x" + entry.address() + "` | `" + qualified + "`" + (entry.probable() ? PROBABLE : "")
            + " | " + String.join(", ", entry.checks()) + " | ";
        Function function = getFunctionAt(address);
        if (function == null) {
            return row + "mismatch: no function at the address |";
        }
        List<String> failed = new ArrayList<>();
        for (String check : entry.checks()) {
            if (!check(function, check)) {
                failed.add(check);
            }
        }
        if (!failed.isEmpty()) {
            return row + "mismatch: " + String.join(", ", failed) + " failed; not named |";
        }
        List<String> result = new ArrayList<>();
        Symbol symbol = function.getSymbol();
        if (!symbol.getName(true).equals(qualified)) {
            if (symbol.getSource() != SourceType.DEFAULT && !isOwnEarlierName(function, symbol)) {
                return row + "kept `" + symbol.getName(true) + "` (" + symbol.getSource() + ") |";
            }
            String earlier = symbol.getSource() == SourceType.DEFAULT ? null : symbol.getName(true);
            Namespace existing = currentProgram.getSymbolTable().getNamespace(entry.namespace(),
                currentProgram.getGlobalNamespace());
            if (existing != null && !currentProgram.getSymbolTable().getSymbols(entry.name(), existing).isEmpty()) {
                return row + "conflict: `" + qualified + "` already names another symbol |";
            }
            if (apply) {
                symbol.setNameAndNamespace(entry.name(), namespace(entry.namespace()), SourceType.ANALYSIS);
                count(earlier == null ? "functions renamed" : "own earlier names corrected");
            }
            if (earlier == null) {
                result.add(apply ? "named" : "would name");
            } else {
                result.add((apply ? "renamed" : "would rename") + " from `" + earlier + "`");
            }
        }
        if (!hasTag(function)) {
            if (apply) {
                function.addTag(TAG);
                count("tags added");
            }
            result.add(apply ? "tagged" : "would tag");
        }
        String comment = COMMENT_PREFIX + TAG + " " + entry.name() + (entry.probable() ? PROBABLE : "") + ": "
            + entry.evidence();
        String plateResult = plate(address, comment, apply);
        if (!plateResult.isEmpty()) {
            result.add(plateResult);
        }
        return row + (result.isEmpty() ? "already applied" : String.join(", ", result)) + " |";
    }

    private boolean hasTag(Function function) {
        for (FunctionTag candidate : function.getTags()) {
            if (candidate.getName().equals(TAG)) {
                return true;
            }
        }
        return false;
    }

    // A name this script set in an earlier run (source ANALYSIS, our tag and our plate comment): it may be
    // corrected when the entry at the address changed.
    private boolean isOwnEarlierName(Function function, Symbol symbol) {
        String plate = getPlateComment(function.getEntryPoint());
        return hasTag(function) && symbol.getSource() == SourceType.ANALYSIS
            && plate != null && plate.startsWith(COMMENT_PREFIX);
    }

    private boolean check(Function function, String check) {
        String[] parts = check.split(":", 2);
        String value = parts[1];
        return switch (parts[0]) {
            case "calls" -> references(function, toAddr(Long.parseLong(value, HEX_RADIX)));
            case "calledby" -> {
                Function caller = getFunctionAt(toAddr(Long.parseLong(value, HEX_RADIX)));
                yield caller != null && references(caller, function.getEntryPoint());
            }
            case "ref" -> {
                boolean found = false;
                for (Reference reference : getReferencesFrom(toAddr(Long.parseLong(value, HEX_RADIX)))) {
                    found |= reference.getToAddress().equals(function.getEntryPoint());
                }
                yield found;
            }
            case "string" -> referencesString(function, value);
            case "import" -> referencesExternal(function, value);
            case "const" -> hasConstant(function, Long.parseLong(value, HEX_RADIX));
            default -> throw new IllegalArgumentException("Unknown check " + check);
        };
    }

    private boolean references(Function function, Address target) {
        for (Address from : function.getBody().getAddresses(true)) {
            for (Reference reference : getReferencesFrom(from)) {
                if (reference.getToAddress().equals(target)) {
                    return true;
                }
            }
        }
        return false;
    }

    private boolean referencesString(Function function, String prefix) {
        for (Address from : function.getBody().getAddresses(true)) {
            for (Reference reference : getReferencesFrom(from)) {
                Data data = getDataAt(reference.getToAddress());
                if (data != null && StringDataInstance.isString(data)) {
                    String text = StringDataInstance.getStringDataInstance(data).getStringValue();
                    if (text != null && text.startsWith(prefix)) {
                        return true;
                    }
                }
            }
        }
        return false;
    }

    private boolean referencesExternal(Function function, String name) {
        for (Address from : function.getBody().getAddresses(true)) {
            for (Reference reference : getReferencesFrom(from)) {
                if (!reference.getToAddress().isExternalAddress()) {
                    continue;
                }
                Symbol target = currentProgram.getSymbolTable().getPrimarySymbol(reference.getToAddress());
                if (target != null && target.getName().equals(name)) {
                    return true;
                }
            }
        }
        return false;
    }

    private boolean hasConstant(Function function, long value) {
        for (Instruction instruction : currentProgram.getListing().getInstructions(function.getBody(), true)) {
            for (int i = 0; i < instruction.getNumOperands(); i++) {
                for (Object object : instruction.getOpObjects(i)) {
                    if (object instanceof Scalar scalar && scalar.getUnsignedValue() == value) {
                        return true;
                    }
                }
            }
        }
        return false;
    }

    private void count(String what) {
        changes.merge(what, 1, Integer::sum);
    }
}
