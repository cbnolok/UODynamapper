// GhidraScript probe (read-only). For each VALUE after OUTPUT_FILE, finds every 4-byte little-endian
// occurrence of VALUE in initialized memory (a pointer stored in a vtable or table) and prints the nearest
// symbol at or before the hit, so a vtable slot offset can be read off.
// Optional tokens "callslot:0xOFF" list every CALL dword ptr [reg + OFF] and CALL reg loaded by
// MOV reg, dword ptr [reg + OFF] just before, with the instructions before the call.
// Usage: TexMipsProbeFindPtr20261209.java OUTPUT_FILE 0xVALUE... [callslot:0xOFF...]
// Writes nothing to the program.
import ghidra.app.script.GhidraScript;
import ghidra.program.model.address.Address;
import ghidra.program.model.listing.*;
import ghidra.program.model.mem.*;
import ghidra.program.model.symbol.*;
import java.io.*;
import java.nio.file.*;
import java.util.*;

public class TexMipsProbeFindPtr20261209 extends GhidraScript {
    private static final int CALL_CONTEXT = 10;
    private static final int MAX_HITS = 200;
    private static final int LOAD_WINDOW = 4;

    private String where(Address a) {
        Function f = getFunctionContaining(a);
        return f == null ? "<no function>" : f.getName(true) + " @ " + f.getEntryPoint();
    }

    public void run() throws Exception {
        String[] args = getScriptArgs();
        String path = args[0].replace("%20", " ");
        PrintWriter out = new PrintWriter(Files.newBufferedWriter(Paths.get(path), StandardOpenOption.CREATE_NEW));
        try {
            String ver = currentProgram.getOptions("Program Information").getString("PE Property[FileVersion]",
                "?");
            out.println("# " + currentProgram.getName() + " FileVersion " + ver + " SHA-256 "
                + currentProgram.getExecutableSHA256());
            Memory mem = currentProgram.getMemory();
            SymbolTable st = currentProgram.getSymbolTable();
            Listing listing = currentProgram.getListing();
            List<String> slots = new ArrayList<>();
            for (int i = 1; i < args.length; i++) {
                if (args[i].startsWith("callslot:")) { slots.add(args[i].substring(9)); continue; }
                long v = Long.parseLong(args[i].replace("0x", ""), 16);
                byte[] pat = new byte[] {(byte) v, (byte) (v >> 8), (byte) (v >> 16), (byte) (v >> 24)};
                out.println("\n## value " + args[i]);
                Address start = currentProgram.getMinAddress();
                int hits = 0;
                while (hits < MAX_HITS) {
                    Address hit = mem.findBytes(start, pat, null, true, monitor);
                    if (hit == null) { break; }
                    hits++;
                    Symbol near = null;
                    SymbolIterator si = st.getSymbolIterator(hit, false);
                    if (si.hasNext()) { near = si.next(); }
                    out.println("  " + hit + "  near " + (near == null ? "?" : near.getName(true) + " @ "
                        + near.getAddress() + String.format(" (+0x%x)", hit.subtract(near.getAddress())))
                        + "  block " + mem.getBlock(hit).getName());
                    start = hit.add(1);
                }
            }
            for (String off : slots) {
                String suffix = "+ " + off + "]";
                out.println("\n## calls through slot " + off);
                InstructionIterator it = listing.getInstructions(true);
                while (it.hasNext() && !monitor.isCancelled()) {
                    Instruction ins = it.next();
                    if (!ins.getMnemonicString().equals("CALL")) { continue; }
                    String op = ins.getDefaultOperandRepresentation(0);
                    boolean match = op.startsWith("dword ptr [") && op.endsWith(suffix);
                    if (!match && !op.contains("[")) {
                        Instruction p = ins.getPrevious();
                        for (int k = 0; k < LOAD_WINDOW && p != null && !match; k++, p = p.getPrevious()) {
                            if (p.getMnemonicString().equals("MOV")
                                && p.getDefaultOperandRepresentation(0).equals(op)
                                && p.getDefaultOperandRepresentation(1).endsWith(suffix)) {
                                match = true;
                            }
                        }
                    }
                    if (!match) { continue; }
                    out.println("  site " + ins.getAddress() + " in " + where(ins.getAddress()));
                    List<Instruction> prev = new ArrayList<>();
                    Instruction p = ins.getPrevious();
                    for (int k = 0; k < CALL_CONTEXT && p != null; k++) { prev.add(0, p); p = p.getPrevious(); }
                    for (Instruction q : prev) { out.println("      " + q.getAddress() + "  " + q); }
                    out.println("   -> " + ins.getAddress() + "  " + ins);
                }
            }
        } finally {
            out.close();
        }
        println("wrote " + path);
    }
}
