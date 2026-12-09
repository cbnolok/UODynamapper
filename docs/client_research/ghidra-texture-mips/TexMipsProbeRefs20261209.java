// GhidraScript probe (read-only). For each token after OUTPUT_FILE:
//   ref:ADDR   every reference to ADDR (data or code), with its type, the instruction and the function;
//   call:ADDR  every CALL to ADDR, with the instructions before it;
//   vt:ADDR:N  the N 4-byte slots of a vtable at ADDR and the function each points to.
// Usage: TexMipsProbeRefs20261209.java OUTPUT_FILE token...   (CREATE_NEW; pass spaces as %20)
// Writes nothing to the program.
import ghidra.app.script.GhidraScript;
import ghidra.program.model.address.Address;
import ghidra.program.model.listing.*;
import ghidra.program.model.symbol.*;
import java.io.*;
import java.nio.file.*;
import java.util.*;

public class TexMipsProbeRefs20261209 extends GhidraScript {
    private static final int CALL_CONTEXT = 8;
    private PrintWriter out;

    private String where(Address a) {
        Function f = getFunctionContaining(a);
        return f == null ? "<no function>" : f.getName(true) + " @ " + f.getEntryPoint();
    }

    public void run() throws Exception {
        String[] args = getScriptArgs();
        String path = args[0].replace("%20", " ");
        out = new PrintWriter(Files.newBufferedWriter(Paths.get(path), StandardOpenOption.CREATE_NEW));
        try {
            String ver = currentProgram.getOptions("Program Information").getString("PE Property[FileVersion]",
                "?");
            out.println("# " + currentProgram.getName() + " FileVersion " + ver + " SHA-256 "
                + currentProgram.getExecutableSHA256());
            Listing listing = currentProgram.getListing();
            ReferenceManager rm = currentProgram.getReferenceManager();
            for (int i = 1; i < args.length; i++) {
                String[] t = args[i].split(":");
                Address a = toAddr(Long.parseLong(t[1].replace("0x", ""), 16));
                if (t[0].equals("ref")) {
                    out.println("\n## refs to " + a);
                    for (Reference r : rm.getReferencesTo(a)) {
                        Instruction ins = listing.getInstructionAt(r.getFromAddress());
                        out.println("  " + r.getFromAddress() + " " + r.getReferenceType() + "  "
                            + (ins == null ? "" : ins.toString()) + "   in " + where(r.getFromAddress()));
                    }
                } else if (t[0].equals("call")) {
                    out.println("\n## calls to " + a + " " + where(a));
                    for (Reference r : rm.getReferencesTo(a)) {
                        if (!r.getReferenceType().isCall()) { continue; }
                        Instruction ins = listing.getInstructionAt(r.getFromAddress());
                        out.println("  site " + r.getFromAddress() + " in " + where(r.getFromAddress()));
                        List<Instruction> prev = new ArrayList<>();
                        Instruction p = ins == null ? null : ins.getPrevious();
                        for (int k = 0; k < CALL_CONTEXT && p != null; k++) { prev.add(0, p); p = p.getPrevious(); }
                        for (Instruction q : prev) { out.println("      " + q.getAddress() + "  " + q); }
                        out.println("   -> " + r.getFromAddress() + "  " + ins);
                    }
                } else if (t[0].equals("vt")) {
                    int n = Integer.parseInt(t[2]);
                    out.println("\n## vtable " + a);
                    for (int k = 0; k < n; k++) {
                        Address slot = a.add(4L * k);
                        Address target = toAddr(getInt(slot) & 0xffffffffL);
                        Function f = getFunctionAt(target);
                        out.println(String.format("  +0x%03x %s %s", 4 * k, target,
                            f == null ? "?" : f.getName(true)));
                    }
                }
            }
        } finally {
            out.close();
        }
        println("wrote " + path);
    }
}
