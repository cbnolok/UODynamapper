// GhidraScript probe (read-only). Lists, for the current program:
//  1. every external D3DX* function and each instruction that calls it (directly, through its IAT slot or
//     through a thunk), with the instructions before the call (the pushed arguments);
//  2. every CALL [reg + 0x114] (IDirect3DDevice9::SetSamplerState) and CALL [reg + 0x5c]
//     (IDirect3DDevice9::CreateTexture), with the instructions before it;
//  3. defined strings matching a mip / filter / texture-quality pattern, with the functions referencing them.
// Usage: TexMipsProbeSites20261209.java OUTPUT_FILE   (created with CREATE_NEW; pass spaces as %20)
// Writes nothing to the program.
import ghidra.app.script.GhidraScript;
import ghidra.program.model.address.Address;
import ghidra.program.model.data.StringDataInstance;
import ghidra.program.model.listing.*;
import ghidra.program.model.symbol.*;
import java.io.*;
import java.nio.file.*;
import java.util.*;
import java.util.regex.Pattern;

public class TexMipsProbeSites20261209 extends GhidraScript {
    private static final int ARGS_BEFORE = 14;
    private static final String SET_SAMPLER_STATE = "+ 0x114]";
    private static final String CREATE_TEXTURE = "+ 0x5c]";
    private static final Pattern STRING_PATTERN = Pattern.compile(
        "(?i).*(mip|aniso|texturequality|texture ?detail|texturelod|lodbias|skiplevel|filtermode|texfilter|"
            + "TextureFilter|Trilinear|Bilinear).*");

    private PrintWriter out;

    private void line(String s) { out.println(s); }

    private void dumpBefore(Instruction call, int n) {
        Function f = getFunctionContaining(call.getAddress());
        line("  site " + call.getAddress() + " in " + (f == null ? "<no function>" : f.getName(true) + " @ "
            + f.getEntryPoint()));
        List<Instruction> prev = new ArrayList<>();
        Instruction p = call.getPrevious();
        for (int i = 0; i < n && p != null; i++) { prev.add(0, p); p = p.getPrevious(); }
        for (Instruction i : prev) { line("      " + i.getAddress() + "  " + i); }
        line("   -> " + call.getAddress() + "  " + call);
    }

    public void run() throws Exception {
        String path = getScriptArgs()[0].replace("%20", " ");
        out = new PrintWriter(Files.newBufferedWriter(Paths.get(path), StandardOpenOption.CREATE_NEW));
        try {
            String ver = currentProgram.getOptions("Program Information").getString("PE Property[FileVersion]",
                "?");
            line("# " + currentProgram.getName() + " FileVersion " + ver + " SHA-256 "
                + currentProgram.getExecutableSHA256());
            Listing listing = currentProgram.getListing();
            ReferenceManager rm = currentProgram.getReferenceManager();

            line("\n## D3DX imports and their call sites");
            FunctionIterator ext = currentProgram.getFunctionManager().getExternalFunctions();
            while (ext.hasNext()) {
                Function f = ext.next();
                if (!f.getName().startsWith("D3DX")) { continue; }
                line("\n" + f.getName());
                Set<Address> targets = new LinkedHashSet<>();
                for (Reference r : rm.getReferencesTo(f.getEntryPoint())) { targets.add(r.getFromAddress()); }
                Address[] thunks = f.getFunctionThunkAddresses(true);
                if (thunks != null) { targets.addAll(Arrays.asList(thunks)); }
                Set<Address> seen = new HashSet<>();
                for (Address t : new ArrayList<>(targets)) {
                    for (Reference r : rm.getReferencesTo(t)) { targets.add(r.getFromAddress()); }
                }
                for (Address a : targets) {
                    Instruction ins = listing.getInstructionAt(a);
                    if (ins == null || !ins.getFlowType().isCall() || !seen.add(a)) { continue; }
                    dumpBefore(ins, ARGS_BEFORE);
                }
                // calls to thunk functions
                if (thunks != null) {
                    for (Address t : thunks) {
                        for (Reference r : rm.getReferencesTo(t)) {
                            Instruction ins = listing.getInstructionAt(r.getFromAddress());
                            if (ins == null || !ins.getFlowType().isCall() || !seen.add(r.getFromAddress())) {
                                continue;
                            }
                            dumpBefore(ins, ARGS_BEFORE);
                        }
                    }
                }
            }

            line("\n## CALL [reg + 0x114] (SetSamplerState) and CALL [reg + 0x5c] (CreateTexture)");
            InstructionIterator it = listing.getInstructions(true);
            while (it.hasNext() && !monitor.isCancelled()) {
                Instruction ins = it.next();
                if (!ins.getMnemonicString().equals("CALL")) { continue; }
                String op = ins.getDefaultOperandRepresentation(0);
                if (!op.startsWith("dword ptr [")) { continue; }
                if (op.endsWith(SET_SAMPLER_STATE)) {
                    line("\nSetSamplerState?");
                    dumpBefore(ins, 8);
                } else if (op.endsWith(CREATE_TEXTURE)) {
                    line("\nCreateTexture?");
                    dumpBefore(ins, 12);
                }
            }

            line("\n## Strings");
            DataIterator di = listing.getDefinedData(true);
            while (di.hasNext() && !monitor.isCancelled()) {
                Data d = di.next();
                if (!d.hasStringValue()) { continue; }
                String s = StringDataInstance.getStringDataInstance(d).getStringValue();
                if (s == null || !STRING_PATTERN.matcher(s).matches()) { continue; }
                line("\n" + d.getAddress() + " \"" + s + "\"");
                for (Reference r : rm.getReferencesTo(d.getAddress())) {
                    Function f = getFunctionContaining(r.getFromAddress());
                    line("  ref " + r.getFromAddress() + " " + (f == null ? "<no function>"
                        : f.getName(true) + " @ " + f.getEntryPoint()));
                }
            }
        } finally {
            out.close();
        }
        println("wrote " + path);
    }
}
